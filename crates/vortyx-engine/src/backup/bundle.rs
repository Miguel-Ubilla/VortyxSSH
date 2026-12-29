//! What a backup contains, how it is gathered from the config directory, and how it is
//! merged back into another one.
//!
//! Import is a **merge by name**, not a wipe: a host or snippet in the file replaces the one
//! with the same name, and everything else on this machine is left as it is. Replacing the
//! whole config from a file would make a stale backup destructive.

use std::collections::HashMap;
use std::fmt;
use std::path::Path;

use anyhow::Context;
use serde::{Deserialize, Serialize};

use super::error::BackupError;
use crate::config::keystore::{StoredKey, read_keystore, sniff_private_key, store_key};
use crate::config::prefs::{UpdatePrefs, read_preferences, store_update_prefs};
use crate::config::recipes::{Recipe, RecipeScope, read_recipes, write_recipes};
use crate::config::{read_inventory, write_inventory};
use crate::ssh::entry::{EntryOrigin, HostEntry};

/// A managed host entry points at its key as `vortyx-key:<id>` inside a backup, because the
/// absolute path of the key file differs from one machine to the next.
const KEY_REF_PREFIX: &str = "vortyx-key:";

/// Everything a backup can hold. Every section is optional: a file made by an older version
/// lacks the sections that did not exist yet, and a file made without a password leaves out
/// the key material. A missing section is never an error and never erases anything.
#[derive(Debug, Default, Serialize, Deserialize)]
pub struct BackupData {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hosts: Option<Vec<HostEntry>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub snippets: Option<Vec<Recipe>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub keys: Option<Vec<KeyBundle>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub update: Option<UpdatePrefs>,
    /// Interface preferences. They live in the webview's own store, so the frontend
    /// supplies them on export and applies them on import; the engine only carries them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ui: Option<serde_json::Value>,
}

/// A managed SSH key together with its private half.
#[derive(Clone, Serialize, Deserialize)]
pub struct KeyBundle {
    pub id: String,
    pub name: String,
    pub created_at: String,
    pub private_key: String,
}

impl fmt::Debug for KeyBundle {
    /// Leaves the key material out, so a `{:?}` can never print it.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("KeyBundle")
            .field("id", &self.id)
            .field("name", &self.name)
            .finish_non_exhaustive()
    }
}

/// What is inside a backup, for showing before anything is imported.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Contents {
    pub hosts: usize,
    pub snippets: usize,
    pub keys: usize,
    /// Whether the file carries passwords or private keys.
    pub has_secrets: bool,
    /// Sections the file does not have: a sign it was written by an older version.
    pub missing: Vec<&'static str>,
}

/// What an import changed.
#[derive(Debug, Default)]
pub struct ImportReport {
    pub hosts_added: usize,
    pub hosts_updated: usize,
    pub snippets_added: usize,
    pub snippets_updated: usize,
    pub keys_added: usize,
    pub keys_reused: usize,
    /// Hosts that pointed at a managed key which the file could not supply.
    pub hosts_without_key: usize,
    /// Interface preferences, to be applied by the frontend.
    pub ui: Option<serde_json::Value>,
}

impl BackupData {
    pub fn contents(&self) -> Contents {
        let mut missing = Vec::new();
        for (present, name) in [
            (self.hosts.is_some(), "hosts"),
            (self.snippets.is_some(), "snippets"),
            (self.update.is_some(), "update"),
            (self.ui.is_some(), "ui"),
        ] {
            if !present {
                missing.push(name);
            }
        }
        let has_secrets = self.keys.as_ref().is_some_and(|k| !k.is_empty())
            || self
                .hosts
                .iter()
                .flatten()
                .any(|h| h.password.as_deref().is_some_and(|p| !p.is_empty()));
        Contents {
            hosts: self.hosts.as_ref().map_or(0, Vec::len),
            snippets: self.snippets.as_ref().map_or(0, Vec::len),
            keys: self.keys.as_ref().map_or(0, Vec::len),
            has_secrets,
            missing,
        }
    }
}

// ---------------------------------------------------------------------------
// Gathering
// ---------------------------------------------------------------------------

/// Reads the current configuration. Passwords and private keys are only included when
/// `include_secrets` is set; the caller sets it only for a protected backup.
pub fn collect(include_secrets: bool, ui: Option<serde_json::Value>) -> anyhow::Result<BackupData> {
    let mut hosts = read_inventory()?;
    let stored = read_keystore()?;
    for host in &mut hosts {
        let managed = host
            .identity_file
            .as_deref()
            .and_then(|path| stored.iter().find(|k| k.path == path));
        if let Some(key) = managed {
            host.identity_file = Some(format!("{KEY_REF_PREFIX}{}", key.id));
        }
    }

    let keys = if include_secrets {
        let mut bundles = Vec::with_capacity(stored.len());
        for key in &stored {
            let private_key = std::fs::read_to_string(&key.path)
                .with_context(|| format!("Failed to read key file {}", key.path))?;
            bundles.push(KeyBundle {
                id: key.id.clone(),
                name: key.name.clone(),
                created_at: key.created_at.clone(),
                private_key,
            });
        }
        Some(bundles)
    } else {
        None
    };

    let mut data = BackupData {
        hosts: Some(hosts),
        snippets: Some(read_recipes()?),
        keys,
        update: Some(read_preferences(None)?.update),
        ui,
    };
    if !include_secrets {
        strip_secrets(&mut data);
    }
    Ok(data)
}

/// Removes everything that would let someone log in: passwords, and the references to keys
/// whose material is not part of the file.
fn strip_secrets(data: &mut BackupData) {
    data.keys = None;
    for host in data.hosts.iter_mut().flatten() {
        host.password = None;
        if host
            .identity_file
            .as_deref()
            .is_some_and(|p| p.starts_with(KEY_REF_PREFIX))
        {
            host.identity_file = None;
        }
    }
}

// ---------------------------------------------------------------------------
// Applying
// ---------------------------------------------------------------------------

/// Merges a backup into the configuration on this machine.
///
/// Everything is validated before the first write, so a bad entry cannot leave the config
/// half-imported.
pub fn apply(mut data: BackupData) -> Result<ImportReport, BackupError> {
    check(&mut data)?;
    let mut report = ImportReport::default();

    let key_paths = import_keys(data.keys.as_deref().unwrap_or_default(), &mut report)?;

    if let Some(incoming) = data.hosts.take() {
        let incoming = resolve_key_refs(incoming, &key_paths, &mut report);
        let merged = merge_hosts(read_inventory()?, incoming, &mut report);
        write_inventory(&merged)?;
    }

    if let Some(incoming) = data.snippets.take() {
        let merged = merge_recipes(read_recipes()?, incoming, &mut report);
        write_recipes(&merged)?;
    }

    if let Some(update) = &data.update {
        store_update_prefs(update)?;
    }

    report.ui = data.ui.take();
    Ok(report)
}

/// Rejects entries that could not be used, and normalises the rest.
fn check(data: &mut BackupData) -> Result<(), BackupError> {
    for host in data.hosts.iter_mut().flatten() {
        host.name = host.name.trim().to_string();
        if host.name.is_empty() || host.hostname.trim().is_empty() {
            return Err(BackupError::Invalid(
                "the backup holds a host without a name or an address".into(),
            ));
        }
        // Only manual hosts are written to `hosts.toml`; whatever the file claims, a restored
        // host is one the user owns.
        host.source = EntryOrigin::Manual;
    }
    for snippet in data.snippets.iter().flatten() {
        if snippet.name.trim().is_empty() || snippet.command.trim().is_empty() {
            return Err(BackupError::Invalid(
                "the backup holds a snippet without a name or a command".into(),
            ));
        }
        if snippet.scope == RecipeScope::Host && snippet.host.as_deref().is_none_or(str::is_empty) {
            return Err(BackupError::Invalid(format!(
                "the snippet '{}' is meant for one host but names none",
                snippet.name
            )));
        }
    }
    for key in data.keys.iter().flatten() {
        sniff_private_key(&key.private_key).map_err(|e| {
            BackupError::Invalid(format!("the key '{}' is not usable: {e}", key.name))
        })?;
    }
    Ok(())
}

/// Brings the backup's keys into the keystore. Gives back, for each key id in the file, the
/// path the key has on this machine.
fn import_keys(
    bundles: &[KeyBundle],
    report: &mut ImportReport,
) -> Result<HashMap<String, String>, BackupError> {
    let mut paths = HashMap::new();
    for bundle in bundles {
        let existing = read_keystore()?;
        let same_name = existing
            .iter()
            .find(|k| k.name.eq_ignore_ascii_case(bundle.name.trim()));

        if let Some(found) = same_name {
            let on_disk = std::fs::read_to_string(&found.path).unwrap_or_default();
            if on_disk.trim() == bundle.private_key.trim() {
                paths.insert(bundle.id.clone(), found.path.clone());
                report.keys_reused += 1;
                continue;
            }
        }

        // A different key under a name already taken is kept beside it, never over it.
        let name = free_name(&bundle.name, &existing);
        let stored = store_key(&name, &bundle.private_key)?;
        paths.insert(bundle.id.clone(), stored.path);
        report.keys_added += 1;
    }
    Ok(paths)
}

fn free_name(wanted: &str, existing: &[StoredKey]) -> String {
    let taken = |n: &str| existing.iter().any(|k| k.name.eq_ignore_ascii_case(n));
    let wanted = wanted.trim();
    if !taken(wanted) {
        return wanted.to_string();
    }
    (2..)
        .map(|n| format!("{wanted} ({n})"))
        .find(|candidate| !taken(candidate))
        .expect("an unbounded range always yields a free name")
}

/// Swaps `vortyx-key:<id>` for the real path of the key on this machine. A reference that
/// cannot be resolved is dropped, and counted so the user is told.
fn resolve_key_refs(
    hosts: Vec<HostEntry>,
    key_paths: &HashMap<String, String>,
    report: &mut ImportReport,
) -> Vec<HostEntry> {
    hosts
        .into_iter()
        .map(|mut host| {
            if let Some(id) = host
                .identity_file
                .as_deref()
                .and_then(|p| p.strip_prefix(KEY_REF_PREFIX))
            {
                host.identity_file = key_paths.get(id).cloned();
                if host.identity_file.is_none() {
                    report.hosts_without_key += 1;
                }
            }
            host
        })
        .collect()
}

/// Upserts `incoming` into `current` by name. The file wins field by field, except for the
/// two credentials: a backup written without secrets must not wipe the ones already here.
fn merge_hosts(
    mut current: Vec<HostEntry>,
    incoming: Vec<HostEntry>,
    report: &mut ImportReport,
) -> Vec<HostEntry> {
    for mut host in incoming {
        match current.iter().position(|h| h.name == host.name) {
            Some(i) => {
                host.password = host.password.or_else(|| current[i].password.take());
                host.identity_file = host
                    .identity_file
                    .or_else(|| current[i].identity_file.take());
                current[i] = host;
                report.hosts_updated += 1;
            }
            None => {
                current.push(host);
                report.hosts_added += 1;
            }
        }
    }
    current
}

/// Upserts `incoming` into `current` by snippet name.
fn merge_recipes(
    mut current: Vec<Recipe>,
    incoming: Vec<Recipe>,
    report: &mut ImportReport,
) -> Vec<Recipe> {
    for snippet in incoming {
        match current.iter().position(|s| s.name == snippet.name) {
            Some(i) => {
                current[i] = snippet;
                report.snippets_updated += 1;
            }
            None => {
                current.push(snippet);
                report.snippets_added += 1;
            }
        }
    }
    current
}

/// Reads a backup file, refusing one that is unreasonably large before loading it.
pub fn read_file(path: &Path) -> Result<String, BackupError> {
    let size = std::fs::metadata(path)
        .with_context(|| format!("Failed to read {}", path.display()))?
        .len();
    if size > super::envelope::MAX_FILE_BYTES as u64 {
        return Err(BackupError::TooLarge);
    }
    Ok(std::fs::read_to_string(path)
        .with_context(|| format!("Failed to read {}", path.display()))?)
}

/// Writes a backup file, which may hold secrets, readable by its owner alone. The file is
/// built beside its destination and renamed into place, so a failed write leaves the
/// previous file untouched.
pub fn write_file(path: &Path, text: &str) -> anyhow::Result<()> {
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, text).with_context(|| format!("Failed to write {}", tmp.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600))
            .with_context(|| format!("Failed to restrict {}", tmp.display()))?;
    }
    if let Err(e) = std::fs::rename(&tmp, path) {
        let _ = std::fs::remove_file(&tmp);
        return Err(e).with_context(|| format!("Failed to save {}", path.display()));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn host(name: &str) -> HostEntry {
        HostEntry {
            name: name.into(),
            hostname: format!("{name}.example.com"),
            source: EntryOrigin::Manual,
            ..HostEntry::default()
        }
    }

    fn recipe(name: &str, command: &str) -> Recipe {
        Recipe {
            name: name.into(),
            command: command.into(),
            scope: RecipeScope::Global,
            host: None,
            tags: None,
            params: None,
        }
    }

    #[test]
    fn verifies_merging_hosts_adds_new_and_replaces_by_name() {
        let mut report = ImportReport::default();
        let mut changed = host("web");
        changed.hostname = "new.example.com".into();

        let merged = merge_hosts(
            vec![host("web"), host("db")],
            vec![changed, host("cache")],
            &mut report,
        );

        let names: Vec<_> = merged.iter().map(|h| h.name.as_str()).collect();
        assert_eq!(names, ["web", "db", "cache"], "hosts not in the file stay");
        assert_eq!(merged[0].hostname, "new.example.com");
        assert_eq!((report.hosts_added, report.hosts_updated), (1, 1));
    }

    #[test]
    fn verifies_a_backup_without_secrets_keeps_the_credentials_already_here() {
        let mut here = host("web");
        here.password = Some("keep-me".into());
        here.identity_file = Some("/keys/web".into());
        let mut report = ImportReport::default();

        let merged = merge_hosts(vec![here], vec![host("web")], &mut report);

        assert_eq!(merged[0].password.as_deref(), Some("keep-me"));
        assert_eq!(merged[0].identity_file.as_deref(), Some("/keys/web"));
    }

    #[test]
    fn verifies_credentials_in_the_file_replace_the_local_ones() {
        let mut here = host("web");
        here.password = Some("old".into());
        let mut there = host("web");
        there.password = Some("new".into());
        let mut report = ImportReport::default();

        let merged = merge_hosts(vec![here], vec![there], &mut report);
        assert_eq!(merged[0].password.as_deref(), Some("new"));
    }

    #[test]
    fn verifies_merging_snippets_upserts_by_name() {
        let mut report = ImportReport::default();
        let merged = merge_recipes(
            vec![recipe("a", "old"), recipe("b", "keep")],
            vec![recipe("a", "new"), recipe("c", "added")],
            &mut report,
        );
        assert_eq!(merged.len(), 3);
        assert_eq!(merged[0].command, "new");
        assert_eq!((report.snippets_added, report.snippets_updated), (1, 1));
    }

    #[test]
    fn verifies_key_references_resolve_to_local_paths() {
        let mut web = host("web");
        web.identity_file = Some(format!("{KEY_REF_PREFIX}prod"));
        let mut ext = host("ext");
        ext.identity_file = Some("~/.ssh/id_ed25519".into());
        let paths = HashMap::from([("prod".to_string(), "/home/me/.config/keys/prod".to_string())]);
        let mut report = ImportReport::default();

        let out = resolve_key_refs(vec![web, ext], &paths, &mut report);

        assert_eq!(
            out[0].identity_file.as_deref(),
            Some("/home/me/.config/keys/prod")
        );
        assert_eq!(out[1].identity_file.as_deref(), Some("~/.ssh/id_ed25519"));
        assert_eq!(report.hosts_without_key, 0);
    }

    #[test]
    fn verifies_an_unresolvable_key_reference_is_dropped_and_counted() {
        let mut web = host("web");
        web.identity_file = Some(format!("{KEY_REF_PREFIX}gone"));
        let mut report = ImportReport::default();

        let out = resolve_key_refs(vec![web], &HashMap::new(), &mut report);

        assert_eq!(out[0].identity_file, None);
        assert_eq!(report.hosts_without_key, 1);
    }

    #[test]
    fn verifies_stripping_secrets_leaves_no_way_to_log_in() {
        let mut web = host("web");
        web.password = Some("hunter2".into());
        web.identity_file = Some(format!("{KEY_REF_PREFIX}prod"));
        let mut ext = host("ext");
        ext.identity_file = Some("~/.ssh/id_ed25519".into());
        let mut data = BackupData {
            hosts: Some(vec![web, ext]),
            keys: Some(vec![KeyBundle {
                id: "prod".into(),
                name: "Prod".into(),
                created_at: String::new(),
                private_key: "PRIVATE".into(),
            }]),
            ..BackupData::default()
        };

        strip_secrets(&mut data);

        let json = serde_json::to_string(&data).unwrap();
        assert!(!json.contains("hunter2"));
        assert!(!json.contains("PRIVATE"));
        let hosts = data.hosts.unwrap();
        assert_eq!(hosts[0].identity_file, None);
        assert_eq!(
            hosts[1].identity_file.as_deref(),
            Some("~/.ssh/id_ed25519"),
            "a path outside the keystore is not a secret"
        );
        assert!(data.keys.is_none());
    }

    #[test]
    fn verifies_an_older_backup_reports_the_sections_it_lacks() {
        let data = BackupData {
            hosts: Some(vec![host("web")]),
            snippets: Some(vec![]),
            ..BackupData::default()
        };
        let contents = data.contents();
        assert_eq!(contents.hosts, 1);
        assert_eq!(contents.missing, ["update", "ui"]);
        assert!(!contents.has_secrets);
    }

    #[test]
    fn verifies_secrets_are_detected_in_a_backup() {
        let mut web = host("web");
        web.password = Some("hunter2".into());
        let data = BackupData {
            hosts: Some(vec![web]),
            ..BackupData::default()
        };
        assert!(data.contents().has_secrets);
    }

    #[test]
    fn verifies_validation_rejects_unusable_entries_and_forces_manual_hosts() {
        let mut bad = BackupData {
            hosts: Some(vec![host("")]),
            ..BackupData::default()
        };
        assert!(matches!(check(&mut bad), Err(BackupError::Invalid(_))));

        let mut bad = BackupData {
            snippets: Some(vec![recipe("x", "  ")]),
            ..BackupData::default()
        };
        assert!(matches!(check(&mut bad), Err(BackupError::Invalid(_))));

        let mut imported = host("web");
        imported.source = EntryOrigin::SshConfig;
        let mut ok = BackupData {
            hosts: Some(vec![imported]),
            ..BackupData::default()
        };
        check(&mut ok).unwrap();
        assert_eq!(ok.hosts.unwrap()[0].source, EntryOrigin::Manual);
    }

    #[test]
    fn verifies_a_taken_key_name_gets_a_numbered_variant() {
        let key = |name: &str| StoredKey {
            id: name.into(),
            name: name.into(),
            key_type: "ssh-ed25519".into(),
            encrypted: false,
            path: String::new(),
            created_at: String::new(),
        };
        let existing = vec![key("Prod"), key("Prod (2)")];
        assert_eq!(free_name("prod", &existing), "prod (3)");
        assert_eq!(free_name("Other", &existing), "Other");
    }

    #[test]
    fn verifies_the_debug_output_of_a_key_never_shows_its_material() {
        let key = KeyBundle {
            id: "a".into(),
            name: "A".into(),
            created_at: String::new(),
            private_key: "TOP-SECRET".into(),
        };
        assert!(!format!("{key:?}").contains("TOP-SECRET"));
    }
}
