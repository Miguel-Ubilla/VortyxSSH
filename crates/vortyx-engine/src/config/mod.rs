//! Modules for the application's configuration.
//!
//! - [`app_config`]  — primary `~/.config/vortyx-desktop/config.toml`
//! - [`ssh_config`]  — parser of `~/.ssh/config`
//! - [`snippets`]    — `~/.config/vortyx-desktop/snippets.toml`
//!
//! The functions at the top level of this module take care of loading and saving
//! the host list (`hosts.toml`).

pub mod keystore;
pub mod openssh_config;
pub mod prefs;
pub mod recipes;

use anyhow::Context;
use serde::{Deserialize, Serialize};

use crate::paths::locations;
use crate::ssh::entry::{EntryOrigin, HostEntry};

// ---------------------------------------------------------------------------
// hosts.toml I/O
// ---------------------------------------------------------------------------

/// TOML wrapper holding the list of hosts.
#[derive(Debug, Default, Serialize, Deserialize)]
struct InventoryDoc {
    #[serde(default)]
    hosts: Vec<HostEntry>,
}

/// Reads the hosts added by hand from `~/.config/vortyx-desktop/hosts.toml`.
///
/// Gives back an empty `Vec` when the file doesn't exist yet.
///
/// # Errors
/// Gives an error when the file is present but can't be read or parsed.
pub fn read_inventory() -> anyhow::Result<Vec<HostEntry>> {
    let path = locations::inventory_file().context("Cannot determine hosts config path")?;

    if !path.exists() {
        return Ok(Vec::new());
    }

    let content = std::fs::read_to_string(&path)
        .with_context(|| format!("Failed to read {}", path.display()))?;

    let file: InventoryDoc =
        toml::from_str(&content).with_context(|| format!("Failed to parse {}", path.display()))?;

    Ok(file.hosts)
}

/// Writes the hosts added by hand (source == `Manual`) to
/// `~/.config/vortyx-desktop/hosts.toml`.
///
/// Hosts that come from the SSH config are deliberately **not** written — they get
/// re-imported from `~/.ssh/config` on every startup.
///
/// # Errors
/// Fails if the directory cannot be created or if writing
/// the file fails.
pub fn write_inventory(hosts: &[HostEntry]) -> anyhow::Result<()> {
    let dir = locations::data_dir().context("Cannot determine app config directory")?;

    std::fs::create_dir_all(&dir)
        .with_context(|| format!("Failed to create directory {}", dir.display()))?;

    let path = dir.join("hosts.toml");

    let manual: Vec<HostEntry> = hosts
        .iter()
        .filter(|h| h.source == EntryOrigin::Manual)
        .cloned()
        .collect();

    let file = InventoryDoc { hosts: manual };
    let content = toml::to_string_pretty(&file).context("Failed to serialise hosts")?;

    // Write into a temp file and rename it to replace atomically (this prevents a
    // corrupt hosts.toml when the process is interrupted halfway through writing).
    let tmp_path = path.with_extension("toml.tmp");
    std::fs::write(&tmp_path, content)
        .with_context(|| format!("Failed to write {}", tmp_path.display()))?;
    if let Err(e) = std::fs::rename(&tmp_path, &path) {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(e).with_context(|| {
            format!(
                "Failed to rename {} to {}",
                tmp_path.display(),
                path.display()
            )
        });
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let perms = std::fs::Permissions::from_mode(0o600);
        let _ = std::fs::set_permissions(&path, perms);
    }

    Ok(())
}

/// Reads every host: the ones added by hand (`hosts.toml`) merged with the ones that
/// come from `~/.ssh/config`.
///
/// Manual entries win over SSH-config entries that share their name.
/// The SSH-config entries are placed after all the manual ones.
///
/// # Errors
/// Gives an error when `hosts.toml` is present but unreadable/malformed.
/// An absent or unreadable `~/.ssh/config` is ignored without notice.
pub fn read_merged_inventory() -> anyhow::Result<Vec<HostEntry>> {
    // 1. Hosts added by hand (from hosts.toml).
    let manual = read_inventory()?;

    // 2. Hosts coming from ~/.ssh/config.
    let mut ssh_hosts: Vec<HostEntry> = Vec::new();
    if let Some(ssh_path) = locations::openssh_config_file()
        && ssh_path.exists()
    {
        match openssh_config::read_config_file(&ssh_path) {
            Ok(h) => ssh_hosts = h,
            Err(e) => tracing::warn!("SSH config parse error: {}", e),
        }
    }

    // 3. Merge: manual names prevail.
    Ok(overlay_inventories(manual, ssh_hosts))
}

/// Combines the hosts added by hand with those imported from `~/.ssh/config`.
///
/// Manual entries are placed first and prevail: an SSH-config host is discarded
/// if a manual host already has its name, or if a manual host lists it as a
/// renamed original (through `original_ssh_host`). That copy still takes
/// `IdentitiesOnly` from the entry it replaces: neither editor offers a field
/// for it, so a snapshot would stay frozen forever.
pub(crate) fn overlay_inventories(
    manual: Vec<HostEntry>,
    ssh_hosts: Vec<HostEntry>,
) -> Vec<HostEntry> {
    let manual_names: std::collections::HashSet<String> =
        manual.iter().map(|h| h.name.clone()).collect();

    // The names the SSH config originally gave to hosts that were renamed afterwards.
    let renamed_ssh_hosts: std::collections::HashSet<String> = manual
        .iter()
        .filter_map(|h| h.original_ssh_host.clone())
        .collect();

    let mut all = manual;
    for copy in &mut all {
        let source = copy.original_ssh_host.as_deref().unwrap_or(&copy.name);
        if let Some(import) = ssh_hosts.iter().find(|h| h.name == source) {
            copy.identities_only = import.identities_only;
        }
    }
    for h in ssh_hosts {
        if !manual_names.contains(&h.name) && !renamed_ssh_hosts.contains(&h.name) {
            all.push(h);
        }
    }
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    fn host(name: &str, source: EntryOrigin) -> HostEntry {
        HostEntry {
            name: name.to_string(),
            source,
            ..HostEntry::default()
        }
    }

    /// A manual host that was renamed from the SSH-config entry called `original`.
    fn renamed(name: &str, original: &str) -> HostEntry {
        HostEntry {
            name: name.to_string(),
            source: EntryOrigin::Manual,
            original_ssh_host: Some(original.to_string()),
            ..HostEntry::default()
        }
    }

    fn names(hosts: &[HostEntry]) -> Vec<&str> {
        hosts.iter().map(|h| h.name.as_str()).collect()
    }

    // --- Tests for merge_hosts (P0.3) ------------------------------------

    #[test]
    fn verifies_merge_empty_both() {
        assert!(overlay_inventories(vec![], vec![]).is_empty());
    }

    #[test]
    fn verifies_merge_manual_only() {
        let out = overlay_inventories(vec![host("a", EntryOrigin::Manual)], vec![]);
        assert_eq!(names(&out), ["a"]);
    }

    #[test]
    fn verifies_merge_ssh_only() {
        let out = overlay_inventories(vec![], vec![host("a", EntryOrigin::SshConfig)]);
        assert_eq!(names(&out), ["a"]);
    }

    #[test]
    fn verifies_merge_manual_listed_before_ssh() {
        let out = overlay_inventories(
            vec![host("m", EntryOrigin::Manual)],
            vec![host("s", EntryOrigin::SshConfig)],
        );
        assert_eq!(names(&out), ["m", "s"]);
    }

    #[test]
    fn verifies_merge_name_collision_manual_wins() {
        let out = overlay_inventories(
            vec![host("web", EntryOrigin::Manual)],
            vec![host("web", EntryOrigin::SshConfig)],
        );
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].source, EntryOrigin::Manual);
    }

    #[test]
    fn verifies_merge_renamed_ssh_host_excluded() {
        let out = overlay_inventories(
            vec![renamed("new", "old")],
            vec![host("old", EntryOrigin::SshConfig)],
        );
        assert_eq!(names(&out), ["new"]);
    }

    #[test]
    fn verifies_merge_renamed_and_collision_combined() {
        // Manual "a" came from renaming ssh "b"; ssh contains both "a" and "b".
        let out = overlay_inventories(
            vec![renamed("a", "b")],
            vec![
                host("a", EntryOrigin::SshConfig),
                host("b", EntryOrigin::SshConfig),
            ],
        );
        assert_eq!(names(&out), ["a"]);
    }

    #[test]
    fn case_copy_follows_identities_only_in_the_ssh_config() {
        let mut only = host("app01", EntryOrigin::SshConfig);
        only.identities_only = true;
        let mut pinned = renamed("renamed", "db");
        pinned.identities_only = true;
        let out = overlay_inventories(
            vec![host("app01", EntryOrigin::Manual), pinned],
            vec![only, host("db", EntryOrigin::SshConfig)],
        );
        assert!(out[0].identities_only, "the line added to ~/.ssh/config");
        assert!(
            !out[1].identities_only,
            "the line removed from ~/.ssh/config"
        );
    }

    #[test]
    fn verifies_merge_multiple_ssh_distinct_names_kept() {
        let out = overlay_inventories(
            vec![],
            vec![
                host("a", EntryOrigin::SshConfig),
                host("b", EntryOrigin::SshConfig),
                host("c", EntryOrigin::SshConfig),
            ],
        );
        assert_eq!(names(&out), ["a", "b", "c"]);
    }

    #[test]
    fn verifies_merge_rename_keeps_unrelated_ssh_host() {
        let out = overlay_inventories(
            vec![renamed("a", "b")],
            vec![
                host("b", EntryOrigin::SshConfig),
                host("c", EntryOrigin::SshConfig),
            ],
        );
        assert_eq!(names(&out), ["a", "c"]);
    }

    // --- Serializing HostsFile (P0.4) ------------------------------------

    #[test]
    fn verifies_hostsfile_roundtrip_preserves_fields() {
        let mut h = host("web", EntryOrigin::Manual);
        h.hostname = "10.0.0.1".to_string();
        h.user = "deploy".to_string();
        h.port = 2222;
        h.tags = vec!["prod".to_string()];
        let toml_str = toml::to_string_pretty(&InventoryDoc { hosts: vec![h] }).unwrap();
        let parsed: InventoryDoc = toml::from_str(&toml_str).unwrap();
        assert_eq!(parsed.hosts.len(), 1);
        let g = &parsed.hosts[0];
        assert_eq!(g.name, "web");
        assert_eq!(g.hostname, "10.0.0.1");
        assert_eq!(g.user, "deploy");
        assert_eq!(g.port, 2222);
        assert_eq!(g.tags, vec!["prod"]);
    }

    #[test]
    fn verifies_hostsfile_save_filter_keeps_only_manual() {
        // Reproduces the `source == Manual` filter that save_hosts applies.
        let hosts = [
            host("m", EntryOrigin::Manual),
            host("s", EntryOrigin::SshConfig),
        ];
        let manual: Vec<HostEntry> = hosts
            .iter()
            .filter(|h| h.source == EntryOrigin::Manual)
            .cloned()
            .collect();
        assert_eq!(names(&manual), ["m"]);
    }

    #[test]
    fn verifies_hostsfile_empty_input_parses_to_empty() {
        let parsed: InventoryDoc = toml::from_str("").unwrap();
        assert!(parsed.hosts.is_empty());
    }

    #[test]
    fn verifies_hostsfile_omits_none_optional_fields() {
        let toml_str = toml::to_string_pretty(&InventoryDoc {
            hosts: vec![host("a", EntryOrigin::Manual)],
        })
        .unwrap();
        assert!(!toml_str.contains("identity_file"));
        assert!(!toml_str.contains("password"));
    }

    #[test]
    fn verifies_hostsfile_password_survives_roundtrip() {
        // Checks that passwords get stored as plaintext.
        let mut h = host("a", EntryOrigin::Manual);
        h.password = Some("secret".to_string());
        let toml_str = toml::to_string_pretty(&InventoryDoc { hosts: vec![h] }).unwrap();
        let parsed: InventoryDoc = toml::from_str(&toml_str).unwrap();
        assert_eq!(parsed.hosts[0].password.as_deref(), Some("secret"));
    }
}
