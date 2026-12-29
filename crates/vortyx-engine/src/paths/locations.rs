use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

/// At startup, rolling log files that are more than this many days old get pruned.
pub const LOG_KEEP_DAYS: u64 = 7;

/// Common prefix of all rolling log files (`vtx.log`, `vtx.log.YYYY-MM-DD`).
const LOG_NAME_PREFIX: &str = "vtx.log";

/// Gives back the path of the user's SSH config file.
///
/// - Linux / macOS: `~/.ssh/config`
/// - Windows:       `%USERPROFILE%\.ssh\config`
///
/// Relies on the `dirs` crate, so `~` is never hardcoded.
pub fn openssh_config_file() -> Option<PathBuf> {
    dirs::home_dir().map(|h| h.join(".ssh").join("config"))
}

/// Gives back the application config directory.
///
/// - Linux:   `~/.config/vortyx-desktop/`
/// - macOS:   `~/Library/Application Support/vortyx-desktop/`
/// - Windows: `%APPDATA%\vortyx-desktop\`
pub fn data_dir() -> Option<PathBuf> {
    dirs::config_dir().map(|d| d.join("vortyx-desktop"))
}

/// Gives back the path of the main application config file.
pub fn preferences_file() -> Option<PathBuf> {
    data_dir().map(|d| d.join("config.toml"))
}

/// Gives back the path of the hosts config file.
pub fn inventory_file() -> Option<PathBuf> {
    data_dir().map(|d| d.join("hosts.toml"))
}

/// Gives back the path of the snippets config file.
pub fn library_file() -> Option<PathBuf> {
    data_dir().map(|d| d.join("snippets.toml"))
}

/// Gives back the path of the managed keys metadata file.
pub fn keystore_file() -> Option<PathBuf> {
    data_dir().map(|d| d.join("keys.toml"))
}

/// Gives back the directory in which managed private keys are kept.
pub fn key_material_dir() -> Option<PathBuf> {
    data_dir().map(|d| d.join("keys"))
}

/// Deletes the rolling log files in `log_dir` that are older than `max_age_days`.
///
/// Best-effort and tolerant of faults: a directory that is missing, an entry that
/// cannot be read, or a delete that fails is skipped instead of being propagated, so
/// cleaning up logs can never block application startup. A file's age comes from the
/// filesystem modification time, so the logic is the same on every OS. Only files
/// whose name begins with `vtx.log` are taken into account, which means config and
/// other data files in that directory are never touched.
///
/// The return value is the count of files removed.
pub fn prune_logs(log_dir: &Path, max_age_days: u64) -> usize {
    let Ok(entries) = std::fs::read_dir(log_dir) else {
        return 0;
    };

    let max_age = Duration::from_secs(max_age_days * 24 * 60 * 60);
    let now = SystemTime::now();
    let mut removed = 0;

    for entry in entries.flatten() {
        let path = entry.path();

        let is_log_file = path
            .file_name()
            .and_then(|name| name.to_str())
            .map(|name| name.starts_with(LOG_NAME_PREFIX))
            .unwrap_or(false);
        if !is_log_file {
            continue;
        }

        let Ok(modified) = entry.metadata().and_then(|meta| meta.modified()) else {
            continue;
        };

        // `duration_since` fails for files with a future date (clock skew);
        // consider those recent and keep them.
        if let Ok(age) = now.duration_since(modified)
            && age > max_age
            && std::fs::remove_file(&path).is_ok()
        {
            removed += 1;
        }
    }

    removed
}
