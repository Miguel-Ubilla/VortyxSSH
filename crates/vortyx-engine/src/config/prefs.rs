use anyhow::Context;
use serde::{Deserialize, Serialize};

/// Preferences of the application, kept in `config.toml`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Preferences {
    pub update: UpdatePrefs,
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

    mutator(&mut config);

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
}
