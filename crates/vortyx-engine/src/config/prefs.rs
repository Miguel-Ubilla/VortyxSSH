use anyhow::Context;
use argon2::{Algorithm, Argon2, Params, Version};
use base64::{Engine as _, engine::general_purpose::STANDARD as B64};
use ring::rand::{SecureRandom, SystemRandom};
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

/// Shortest password accepted for the startup app lock.
pub const MIN_APP_PASSWORD_CHARS: usize = 6;

const LOCK_KEY_LEN: usize = 32;
const LOCK_SALT_LEN: usize = 16;
const LOCK_MEMORY_KIB: u32 = 64 * 1024;
const LOCK_PASSES: u32 = 3;
const LOCK_LANES: u32 = 1;

/// Preferences of the application, kept in `config.toml`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Preferences {
    pub update: UpdatePrefs,
    pub security: SecurityPrefs,
}

/// Settings for the startup password lock.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct SecurityPrefs {
    /// Whether the app asks for a password on startup.
    pub lock_enabled: bool,
    /// Argon2id hash of the startup password; empty when disabled.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub password_hash: String,
}

/// Settings for the update checker.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct UpdatePrefs {
    /// Look on GitHub Releases for a newer version when starting up.
    pub check_on_startup: bool,
    /// Version that the user decided to skip; it is not offered ever again.
    pub skip_version: String,
}

impl Default for UpdatePrefs {
    fn default() -> Self {
        Self {
            check_on_startup: true,
            skip_version: String::new(),
        }
    }
}

// ---------------------------------------------------------------------------
// Config file loading
// ---------------------------------------------------------------------------

/// Reads the application config from `primary_file`, falling back to the default
/// location (`config.toml` in the app config directory) if `primary_file` is `None`.
///
/// When the config file is absent this is silently ignored and
/// [`Preferences::default`] is returned.  Parse errors are propagated, so the user
/// sees them at startup.
///
/// # Errors
/// An error comes back only when the file exists but cannot be read or parsed.
pub fn read_preferences(path: Option<&std::path::Path>) -> anyhow::Result<Preferences> {
    use crate::paths::locations;

    let config_path = match path {
        Some(p) => p.to_path_buf(),
        None => match locations::preferences_file() {
            Some(p) => p,
            None => return Ok(Preferences::default()),
        },
    };

    if !config_path.exists() {
        return Ok(Preferences::default());
    }

    let content = std::fs::read_to_string(&config_path)
        .with_context(|| format!("Failed to read config: {}", config_path.display()))?;

    let config: Preferences = toml::from_str(&content)
        .with_context(|| format!("Failed to parse config: {}", config_path.display()))?;

    Ok(config)
}

/// Reads the config from disk (or a default one), runs `mutator` on it, and writes
/// it back. Reading anew from disk keeps unrelated edits from being overwritten.
///
/// # Errors
/// An error is returned if the config file cannot be read, parsed, or written.
fn write_preferences<F: FnOnce(&mut Preferences)>(mutator: F) -> anyhow::Result<()> {
    try_write_preferences(|config| {
        mutator(config);
        Ok(())
    })
}

fn try_write_preferences<F: FnOnce(&mut Preferences) -> anyhow::Result<()>>(
    mutator: F,
) -> anyhow::Result<()> {
    use crate::paths::locations;

    let Some(config_path) = locations::preferences_file() else {
        anyhow::bail!("Cannot determine config path for this platform");
    };

    if let Some(parent) = config_path.parent() {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("Failed to create config directory: {}", parent.display()))?;
    }

    let mut config = if config_path.exists() {
        let content = std::fs::read_to_string(&config_path)
            .with_context(|| format!("Failed to read config: {}", config_path.display()))?;
        toml::from_str::<Preferences>(&content)
            .with_context(|| format!("Failed to parse config: {}", config_path.display()))?
    } else {
        Preferences::default()
    };

    mutator(&mut config)?;

    let content = toml::to_string_pretty(&config).context("Failed to serialize config")?;
    std::fs::write(&config_path, content)
        .with_context(|| format!("Failed to write config: {}", config_path.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let perms = std::fs::Permissions::from_mode(0o600);
        let _ = std::fs::set_permissions(&config_path, perms);
    }

    Ok(())
}

/// Writes the update-checker preferences into the `[update]` section of the
/// config file.
///
/// # Errors
/// An error is returned if the config file cannot be written or parsed.
pub fn store_update_prefs(update: &UpdatePrefs) -> anyhow::Result<()> {
    let update = update.clone();
    write_preferences(move |config| config.update = update)
}

/// Returns whether the startup app lock is enabled and has a password hash configured.
///
/// # Errors
/// An error is returned if the config file exists but cannot be read or parsed.
pub fn is_app_lock_enabled(path: Option<&std::path::Path>) -> anyhow::Result<bool> {
    let prefs = read_preferences(path)?;
    Ok(prefs.security.lock_enabled && !prefs.security.password_hash.is_empty())
}

/// Enables, updates, or disables the startup app lock in `config.toml`.
///
/// When the lock is already enabled, `current_password` must match the stored hash.
/// Passing `Some(new_password)` enables (or changes) the lock; passing `None` disables it.
///
/// # Errors
/// Returns an error if the current password is wrong, the new password is too short,
/// or `config.toml` cannot be read or written.
pub fn configure_app_lock(
    current_password: Option<&str>,
    new_password: Option<&str>,
) -> anyhow::Result<bool> {
    let next_hash = new_password.map(hash_app_password).transpose()?;
    let enabled = next_hash.is_some();

    try_write_preferences(move |config| {
        if config.security.lock_enabled && !config.security.password_hash.is_empty() {
            let matches = current_password
                .is_some_and(|pw| verify_app_password(pw, &config.security.password_hash));
            if !matches {
                anyhow::bail!("Current password is incorrect.");
            }
        }
        match next_hash {
            Some(hash) => {
                config.security.lock_enabled = true;
                config.security.password_hash = hash;
            }
            None => {
                config.security.lock_enabled = false;
                config.security.password_hash.clear();
            }
        }
        Ok(())
    })?;

    Ok(enabled)
}

/// Checks `password` against the stored app-lock hash in `config.toml`.
/// Returns `Ok(true)` if the lock is not enabled or the password matches.
///
/// # Errors
/// Returns an error if `config.toml` exists but cannot be read or parsed.
pub fn verify_stored_app_password(password: &str) -> anyhow::Result<bool> {
    let prefs = read_preferences(None)?;
    if !prefs.security.lock_enabled || prefs.security.password_hash.is_empty() {
        return Ok(true);
    }
    Ok(verify_app_password(password, &prefs.security.password_hash))
}

/// Hashes `password` with Argon2id and a random 16-byte salt.
///
/// # Errors
/// Returns an error if `password` is shorter than [`MIN_APP_PASSWORD_CHARS`]
/// or if random salt generation / hashing fails.
pub fn hash_app_password(password: &str) -> anyhow::Result<String> {
    if password.chars().count() < MIN_APP_PASSWORD_CHARS {
        anyhow::bail!("Password must be at least {MIN_APP_PASSWORD_CHARS} characters.");
    }
    let mut salt = [0u8; LOCK_SALT_LEN];
    SystemRandom::new()
        .fill(&mut salt)
        .map_err(|_| anyhow::anyhow!("Failed to generate random salt"))?;

    let mut derived = Zeroizing::new([0u8; LOCK_KEY_LEN]);
    let params = Params::new(LOCK_MEMORY_KIB, LOCK_PASSES, LOCK_LANES, Some(LOCK_KEY_LEN))
        .map_err(|e| anyhow::anyhow!("Invalid Argon2 parameters: {e}"))?;
    Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
        .hash_password_into(password.as_bytes(), &salt, derived.as_mut())
        .map_err(|e| anyhow::anyhow!("Failed to hash password: {e}"))?;

    Ok(format!(
        "argon2id$v19$m={LOCK_MEMORY_KIB},t={LOCK_PASSES},p={LOCK_LANES}${}${}",
        B64.encode(salt),
        B64.encode(*derived)
    ))
}

/// Verifies `password` against a stored Argon2id hash string in constant time.
pub fn verify_app_password(password: &str, stored: &str) -> bool {
    let mut parts = stored.split('$');
    let (Some("argon2id"), Some("v19"), Some(params_str), Some(salt_b64), Some(hash_b64), None) = (
        parts.next(),
        parts.next(),
        parts.next(),
        parts.next(),
        parts.next(),
        parts.next(),
    ) else {
        return false;
    };

    let (mut mem, mut passes, mut lanes) = (None, None, None);
    for kv in params_str.split(',') {
        let Some((k, v)) = kv.split_once('=') else {
            return false;
        };
        match k {
            "m" => mem = v.parse::<u32>().ok(),
            "t" => passes = v.parse::<u32>().ok(),
            "p" => lanes = v.parse::<u32>().ok(),
            _ => return false,
        }
    }
    let (Some(m), Some(t), Some(p)) = (mem, passes, lanes) else {
        return false;
    };
    if !(8..=1024 * 1024).contains(&m) || !(1..=16).contains(&t) || !(1..=16).contains(&p) {
        return false;
    }

    let Ok(salt) = B64.decode(salt_b64) else {
        return false;
    };
    let Ok(expected) = B64.decode(hash_b64) else {
        return false;
    };
    if !(8..=64).contains(&salt.len()) || expected.len() != LOCK_KEY_LEN {
        return false;
    }

    let Ok(params) = Params::new(m, t, p, Some(LOCK_KEY_LEN)) else {
        return false;
    };
    let mut derived = Zeroizing::new([0u8; LOCK_KEY_LEN]);
    if Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
        .hash_password_into(password.as_bytes(), &salt, derived.as_mut())
        .is_err()
    {
        return false;
    }

    let mut diff = 0u8;
    for (a, b) in derived.iter().zip(expected.iter()) {
        diff |= a ^ b;
    }
    diff == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn verifies_update_config_defaults_to_enabled() {
        let cfg = UpdatePrefs::default();
        assert!(cfg.check_on_startup);
        assert!(cfg.skip_version.is_empty());
    }

    /// A config file that lacks an `[update]` section, or that has sections this build
    /// no longer recognises, must still parse and use the default update settings.
    #[test]
    fn verifies_config_without_update_section_parses() {
        let cfg: Preferences = toml::from_str("[ui]\ntheme = \"nord\"\n").unwrap();
        assert!(cfg.update.check_on_startup);
    }

    #[test]
    fn verifies_update_config_round_trips_through_toml() {
        let mut cfg = Preferences::default();
        cfg.update.check_on_startup = false;
        cfg.update.skip_version = "1.2.3".to_string();

        let serialized = toml::to_string_pretty(&cfg).unwrap();
        let parsed: Preferences = toml::from_str(&serialized).unwrap();
        assert!(!parsed.update.check_on_startup);
        assert_eq!(parsed.update.skip_version, "1.2.3");
    }

    #[test]
    fn verifies_app_password_hash_and_verification() {
        let hash = hash_app_password("secret-pass").expect("hash");
        assert!(hash.starts_with("argon2id$v19$"));
        assert!(verify_app_password("secret-pass", &hash));
        assert!(!verify_app_password("wrong-pass", &hash));
        assert!(!verify_app_password("secret-pass", "malformed"));
    }

    #[test]
    fn verifies_short_app_password_is_rejected() {
        assert!(hash_app_password("12345").is_err());
    }
}
