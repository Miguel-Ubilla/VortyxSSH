//! Generation of local key pairs and naming of their files.

use anyhow::{Context, Result, anyhow};
use std::path::PathBuf;
use tracing::info;

// ---------------------------------------------------------------------------
// Constant values
// ---------------------------------------------------------------------------

use super::*;

/// Creates an Ed25519 SSH key pair and saves it to disk.
///
/// The paths of the private and public key files are returned.
///
/// # Errors
/// An error is returned when key generation or file I/O fails.
///
/// # Safety
/// - The private key is written using mode 0600.
/// - The .ssh directory gets created with mode 0700 when it is missing.
pub async fn mint_key_pair(host_name: &str, key_type: KeyAlgorithm) -> Result<(PathBuf, PathBuf)> {
    let sanitized = safe_file_stem(host_name);
    let key_filename = format!("vtx_{}_{}", sanitized, key_type.file_suffix());

    let ssh_dir = dirs::home_dir()
        .ok_or_else(|| anyhow!("Cannot determine home directory"))?
        .join(".ssh");

    // Make the .ssh directory when it is missing.
    tokio::fs::create_dir_all(&ssh_dir)
        .await
        .with_context(|| format!("Failed to create {}", ssh_dir.display()))?;

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let perms = std::fs::Permissions::from_mode(0o700);
        tokio::fs::set_permissions(&ssh_dir, perms)
            .await
            .with_context(|| format!("Failed to set permissions on {}", ssh_dir.display()))?;
    }

    let private_key_path = ssh_dir.join(&key_filename);
    let public_key_path = ssh_dir.join(format!("{key_filename}.pub"));

    // See whether the key is already there - if it is, reuse it rather than failing.
    if private_key_path.exists() && public_key_path.exists() {
        info!(
            "Key already exists for {}, reusing: {}",
            host_name,
            private_key_path.display()
        );
        return Ok((private_key_path, public_key_path));
    }

    // Create the key pair by calling ssh-keygen directly, to guarantee macOS OpenSSH compatibility.
    // With ssh-keygen the key has the right format (OpenSSH) from the very beginning.
    info!(
        "Generating {} key pair for {}",
        key_type.file_suffix(),
        host_name
    );

    let key_type_arg = match key_type {
        KeyAlgorithm::Ed25519 => "ed25519",
    };

    let mut keygen_cmd = tokio::process::Command::new("ssh-keygen");
    keygen_cmd
        .arg("-t")
        .arg(key_type_arg)
        .arg("-f")
        .arg(&private_key_path)
        .arg("-N")
        .arg("") // Empty passphrase
        .arg("-C")
        .arg(format!("vtx-{host_name}")); // Key comment

    // CREATE_NO_WINDOW: the GUI has no console it can give the child, so otherwise
    // Windows opens a new one for it. Output is piped in both cases, so nothing is lost.
    #[cfg(windows)]
    keygen_cmd.creation_flags(0x0800_0000);

    let keygen_output = keygen_cmd
        .output()
        .await
        .context("Failed to run ssh-keygen for key generation")?;

    if !keygen_output.status.success() {
        let stderr = String::from_utf8_lossy(&keygen_output.stderr);
        return Err(anyhow!("ssh-keygen failed to generate key: {stderr}"));
    }

    // Make sure the private key has the right permissions (ssh-keygen ought to set this, but be explicit)
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let perms = std::fs::Permissions::from_mode(0o600);
        tokio::fs::set_permissions(&private_key_path, perms)
            .await
            .with_context(|| {
                format!(
                    "Failed to set permissions on private key {}",
                    private_key_path.display()
                )
            })?;
    }

    info!(
        "Generated key pair:\n  Private: {}\n  Public: {}",
        private_key_path.display(),
        public_key_path.display()
    );

    Ok((private_key_path, public_key_path))
}

/// Cleans up a hostname so it can be used in a key filename.
///
/// - Non-alphanumeric characters (except `-`, `_`, `.`) are replaced with `_`
/// - The result is truncated to NAME_LEN_CAP
/// - "unnamed_host" is returned for empty input
///
/// # Examples
/// ```
/// use vortyx_engine::ssh::provision::safe_file_stem;
///
/// assert_eq!(safe_file_stem("web-prod-1"), "web-prod-1");
/// assert_eq!(safe_file_stem("my server (prod)"), "my_server__prod_");
/// assert_eq!(safe_file_stem("../../etc/passwd"), "______etc_passwd");
/// assert_eq!(safe_file_stem(""), "unnamed_host");
/// ```
pub fn safe_file_stem(hostname: &str) -> String {
    if hostname.is_empty() {
        return "unnamed_host".to_string();
    }

    let sanitized: String = hostname
        .chars()
        .map(|c| {
            // Only alphanumerics, hyphens, and underscores are allowed.
            // Dots get replaced in order to prevent path traversal attacks (../../etc/passwd).
            if c.is_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .take(NAME_LEN_CAP)
        .collect();

    if sanitized.is_empty() {
        "unnamed_host".to_string()
    } else {
        sanitized
    }
}
