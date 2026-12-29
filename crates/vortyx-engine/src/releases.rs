//! Looking up releases for the desktop app.
//!
//! Queries the GitHub Releases API to find out if a newer version is available and,
//! for package installs the Tauri updater is unable to handle, fetches an asset whose
//! checksum has been verified. Swapping out the running executable is left to the
//! desktop updater plugin.

use std::path::Path;
use std::time::Duration;

use anyhow::{Context, Result};
use semver::Version;
use sha2::{Digest, Sha256};

/// The GitHub repository where Vortyx SSH releases are hosted.
const REPOSITORY_SLUG: &str = "Miguel-Ubilla/VortyxSSH";
/// Time limit for API metadata requests.
const API_TIMEOUT: Duration = Duration::from_secs(8);
/// Time limit for installer downloads.
const ASSET_TIMEOUT: Duration = Duration::from_secs(120);

// ---------------------------------------------------------------------------
// Update information
// ---------------------------------------------------------------------------

/// A newer release found by [`look_for_newer`].
#[derive(Debug, Clone)]
pub struct ReleaseNotice {
    /// The version this binary reports (no leading `v`).
    pub current: String,
    /// The most recent released version (no leading `v`).
    pub latest: String,
    /// Git tag for the most recent release (e.g. `v1.0.2`).
    pub tag: String,
}

impl ReleaseNotice {
    /// The URL of the release page.
    pub fn page_url(&self) -> String {
        format!(
            "https://github.com/{REPOSITORY_SLUG}/releases/tag/{}",
            self.tag
        )
    }
}

// ---------------------------------------------------------------------------
// Checking the version
// ---------------------------------------------------------------------------

/// Asks GitHub for the most recent release. Gives `Some` solely if a strictly
/// newer version is out. A network or parse error produces `None`, so a check
/// that fails never interferes with startup.
pub async fn look_for_newer() -> Option<ReleaseNotice> {
    let current = env!("CARGO_PKG_VERSION");
    let tag = newest_tag().await.ok()?;
    let latest = tag.trim_start_matches('v').to_string();

    if !outranks(&latest, current) {
        return None;
    }

    Some(ReleaseNotice {
        current: current.to_string(),
        latest,
        tag,
    })
}

/// Gives `true` if `latest` is a strictly higher semver than `current`.
/// A version that cannot be parsed gives `false` — bad data must never trigger a nag.
fn outranks(latest: &str, current: &str) -> bool {
    match (Version::parse(latest), Version::parse(current)) {
        (Ok(l), Ok(c)) => l > c,
        _ => false,
    }
}

/// A minimal portion of the GitHub release JSON payload.
#[derive(serde::Deserialize)]
struct ReleaseDoc {
    tag_name: String,
}

/// Retrieves the `tag_name` of the most recent (non-prerelease) GitHub release.
async fn newest_tag() -> Result<String> {
    let url = format!("https://api.github.com/repos/{REPOSITORY_SLUG}/releases/latest");
    let release: ReleaseDoc = build_http()?
        .get(&url)
        .send()
        .await
        .context("release request failed")?
        .error_for_status()
        .context("release request returned an error status")?
        .json()
        .await
        .context("failed to decode release JSON")?;
    Ok(release.tag_name)
}

// ---------------------------------------------------------------------------
// Downloads with verification
// ---------------------------------------------------------------------------

/// Downloads a release asset, checks its SHA-256 against the `SHA256SUMS` of the
/// same release, and then writes it to `dest`.
pub async fn fetch_checked_asset(tag: &str, asset_name: &str, dest: &Path) -> Result<()> {
    let client = build_http_with(ASSET_TIMEOUT)?;
    let base = format!("https://github.com/{REPOSITORY_SLUG}/releases/download/{tag}");
    let asset_url = format!("{base}/{asset_name}");
    let sums_url = format!("{base}/SHA256SUMS");
    let (bytes, sums) =
        tokio::try_join!(get_bytes(&client, &asset_url), get_text(&client, &sums_url),)?;
    confirm_digest(&bytes, &sums, asset_name)?;
    std::fs::write(dest, &bytes).with_context(|| format!("failed to write {}", dest.display()))?;
    Ok(())
}

/// Creates the shared HTTP client. A `User-Agent` header is mandatory for GitHub.
fn build_http() -> Result<reqwest::Client> {
    build_http_with(API_TIMEOUT)
}

fn build_http_with(timeout: Duration) -> Result<reqwest::Client> {
    // An `Err` merely indicates that a provider is already installed (e.g. by the
    // Tauri updater plugin), which is precisely what is required.
    let _ = rustls::crypto::ring::default_provider().install_default();
    reqwest::Client::builder()
        .user_agent(concat!("vortyx-desktop/", env!("CARGO_PKG_VERSION")))
        .timeout(timeout)
        .build()
        .context("failed to build HTTP client")
}

async fn get_bytes(client: &reqwest::Client, url: &str) -> Result<Vec<u8>> {
    let bytes = client
        .get(url)
        .send()
        .await?
        .error_for_status()?
        .bytes()
        .await?;
    Ok(bytes.to_vec())
}

async fn get_text(client: &reqwest::Client, url: &str) -> Result<String> {
    let text = client
        .get(url)
        .send()
        .await?
        .error_for_status()?
        .text()
        .await?;
    Ok(text)
}

/// Checks the `archive` bytes against the `SHA256SUMS` line for `archive_name`.
fn confirm_digest(archive: &[u8], sums: &str, archive_name: &str) -> Result<()> {
    let expected = sums
        .lines()
        .find_map(|line| {
            let (hash, name) = line.split_once("  ")?;
            (name.trim() == archive_name).then(|| hash.trim().to_lowercase())
        })
        .with_context(|| format!("no checksum entry for {archive_name}"))?;

    let mut hasher = Sha256::new();
    hasher.update(archive);
    let actual = format!("{:x}", hasher.finalize());

    if actual != expected {
        anyhow::bail!("checksum mismatch: expected {expected}, got {actual}");
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Test suite
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    /// `reqwest` is compiled with no bundled TLS provider; creating a client before one
    /// is installed causes a panic. This protects the explicit install in `build_http`.
    #[test]
    fn http_client_builds_with_the_ring_provider() {
        build_http().expect("client builds");
        build_http_with(ASSET_TIMEOUT).expect("download client builds");
    }

    #[test]
    fn verifies_is_newer_compares_semver() {
        assert!(outranks("1.0.2", "1.0.1"));
        assert!(outranks("1.1.0", "1.0.9"));
        assert!(outranks("2.0.0", "1.9.9"));
        assert!(!outranks("1.0.1", "1.0.1"));
        assert!(!outranks("1.0.0", "1.0.1"));
        // Versions that cannot be parsed never cause an update prompt.
        assert!(!outranks("not-a-version", "1.0.1"));
        assert!(!outranks("1.0.2", "garbage"));
    }

    #[test]
    fn verifies_checksum_verification() {
        let archive = b"release archive contents";
        let mut hasher = Sha256::new();
        hasher.update(archive);
        let digest = format!("{:x}", hasher.finalize());

        let sums = format!("{digest}  vortyx-desktop-x86_64.deb\nffff  vortyx-desktop-other.deb\n");
        assert!(confirm_digest(archive, &sums, "vortyx-desktop-x86_64.deb").is_ok());

        // Incorrect contents are rejected.
        assert!(confirm_digest(b"tampered", &sums, "vortyx-desktop-x86_64.deb").is_err());
        // An absent entry is rejected.
        assert!(confirm_digest(archive, &sums, "vortyx-desktop-missing.deb").is_err());
    }
}
