use tauri::{AppHandle, State};
use tauri_specta::Event;

use vortyx_engine::config::{read_inventory, write_inventory};
use vortyx_engine::ssh::entry::{EntryOrigin, HostEntry};

use crate::fault::IpcFailure;
use crate::payloads::{HostDraftPayload, HostPayload, validate_icon, validate_rules};
use crate::runtime::AppRuntime;
use crate::signals;

/// Give back the cached host list (filled in at startup / on reload).
#[tauri::command]
#[specta::specta]
pub fn fetch_inventory(state: State<'_, AppRuntime>) -> Result<Vec<HostPayload>, IpcFailure> {
    Ok(state.host_payloads())
}

/// Force a metric poll of every host right away. It serves the refresh
/// cadence driven by settings; it does nothing until the pollers have started.
#[tauri::command]
#[specta::specta]
pub fn resample_metrics(state: State<'_, AppRuntime>) -> Result<(), IpcFailure> {
    state.resample_all();
    Ok(())
}

/// Re-read hosts from the shared config, update the cache, restart the pollers,
/// align running tunnels with the edit, and broadcast the new list through
/// `hosts-loaded`, followed by the status of every live tunnel. It is also
/// the startup entry point: the frontend invokes it once its event bridge is ready,
/// and that is when tunnels autostart.
#[tauri::command]
#[specta::specta]
pub async fn rescan_inventory(
    app: AppHandle,
    state: State<'_, AppRuntime>,
) -> Result<(), IpcFailure> {
    // Start the one-shot update check at startup first: the frontend calls `rescan_inventory`
    // only once its event bridge is listening (so `update-available` is not lost), and
    // running it ahead of the load, which can fail, means a malformed config cannot also
    // hide the update banner for the session.
    if state.claim_release_probe() {
        tauri::async_runtime::spawn(crate::ipc::release::boot_release_probe(state.bus()));
    }
    // Parsing hosts.toml + ~/.ssh/config is blocking I/O — it stays off the async
    // worker, so commands in flight and the event bridge do not stall.
    let hosts = tauri::async_runtime::spawn_blocking(vortyx_engine::config::read_merged_inventory)
        .await
        .map_err(|e| IpcFailure {
            message: format!("host load task failed: {e}"),
        })?
        .map_err(|e| IpcFailure {
            message: e.to_string(),
        })?;
    state.replace_inventory(hosts);
    state.restart_schedulers();
    state.sync_forwards();
    state.autostart_forwards();
    let _ = signals::InventoryLoaded(state.host_payloads()).emit(&app);
    state.replay_forward_states(|host_name, status| {
        let _ = signals::ForwardStateChanged {
            host_name: host_name.to_string(),
            status: status.clone(),
        }
        .emit(&app);
    });
    Ok(())
}

/// Create or modify a host and save it to `hosts.toml`.
/// It upserts by name. Editing an SSH-config import adopts it: the saved copy is a manual
/// entry that `overlay_inventories` then favours over the parsed one, so `~/.ssh/config`
/// itself is still never written. Afterwards the frontend calls `rescan_inventory` to
/// refresh the merged cache + restart the pollers. Secrets remain on the backend: the
/// payload's password/identity never left it.
#[tauri::command]
#[specta::specta]
pub async fn upsert_host_entry(
    input: HostDraftPayload,
    state: State<'_, AppRuntime>,
) -> Result<(), IpcFailure> {
    validate_rules(&input.local_forwards).map_err(|message| IpcFailure { message })?;
    validate_icon(input.icon.as_deref()).map_err(|message| IpcFailure { message })?;
    // Only the parsed import records its bastion and key path, and neither of them
    // crosses the boundary, so they are read from the cache before the write is
    // handed to a blocking task.
    let imported = state
        .entry_named(&input.name)
        .filter(|h| h.source == EntryOrigin::SshConfig);
    save_inventory(move |hosts| merge_entry(hosts, input, imported)).await
}

/// Remove a manual host by name and save the result. Just manual
/// entries live in `hosts.toml`, so an SSH-config name — or a missing one — is a successful
/// no-op: the desired end state (absent) is already in place.
#[tauri::command]
#[specta::specta]
pub async fn remove_host_entry(name: String) -> Result<(), IpcFailure> {
    save_inventory(move |hosts| drop_entry(hosts, &name)).await
}

/// Upsert `input` in the manual host list by name. A new name is appended; an existing
/// name is edited in place and **keeps every field the edit form cannot see**
/// — password, identity file, and proxy jump (the outbound `HostPayload` leaves out all
/// three, so the form shows them blank on edit), along with key-setup metadata, the
/// SSH-config rename origin, `IdentitiesOnly`, and a monitoring mode that the payload
/// omitted. Editing notes, for example, therefore never discards a stored secret or a
/// recorded key setup. A secret that is provided still overwrites the old one.
fn merge_entry(hosts: &mut Vec<HostEntry>, input: HostDraftPayload, imported: Option<HostEntry>) {
    // A missing monitoring mode means "unchanged", not "back to SSH" — losing it
    // would quietly begin logging in to a device chosen only for reachability.
    let monitoring_given = input.monitoring.is_some();
    let mut host = HostEntry::from(input);
    match hosts.iter().position(|h| h.name == host.name) {
        Some(i) => {
            let existing = &hosts[i];
            if !monitoring_given {
                host.monitoring = existing.monitoring;
                host.monitor_port = existing.monitor_port;
            }
            host.password = host.password.or_else(|| existing.password.clone());
            host.identity_file = host
                .identity_file
                .or_else(|| existing.identity_file.clone());
            host.proxy_jump = host.proxy_jump.or_else(|| existing.proxy_jump.clone());
            host.identities_only = existing.identities_only;
            host.key_setup_date = existing.key_setup_date.clone();
            host.password_auth_disabled = existing.password_auth_disabled;
            host.original_ssh_host = existing.original_ssh_host.clone();
            hosts[i] = host;
        }
        None => {
            // Either a brand-new host or the first save of an SSH-config import — only the
            // import has something to rescue. The form never saw its `ProxyJump` or
            // identity file, and a copy lacking the bastion would dial the target
            // address directly, which is precisely the hazard this copy guards against.
            if let Some(imported) = imported {
                host.proxy_jump = host.proxy_jump.or(imported.proxy_jump);
                host.identity_file = host.identity_file.or(imported.identity_file);
                host.identities_only = imported.identities_only;
                // The `~/.ssh/config` entry that this copy replaces. It does nothing while the
                // names match — `overlay_inventories` already discards the import by name — but
                // it is what keeps the import hidden after the copy is renamed, and
                // the route through which another host's `ProxyJump` alias resolves.
                host.original_ssh_host = Some(host.name.clone());
            }
            hosts.push(host);
        }
    }
}

/// Remove the host called `name` from the manual list. A name that is missing does
/// nothing — the desired end state (absent) is already in place.
fn drop_entry(hosts: &mut Vec<HostEntry>, name: &str) {
    hosts.retain(|h| h.name != name);
}

/// Read the manual host list, run `mutate` on it, and write it back away from the async
/// worker (parsing + atomic write are blocking I/O). `write_inventory` filters again down
/// to manual entries, so SSH-config imports are never saved.
async fn save_inventory(
    mutate: impl FnOnce(&mut Vec<HostEntry>) + Send + 'static,
) -> Result<(), IpcFailure> {
    tauri::async_runtime::spawn_blocking(move || {
        let mut hosts = read_inventory()?;
        mutate(&mut hosts);
        write_inventory(&hosts)
    })
    .await
    .map_err(|e| IpcFailure {
        message: format!("host save task failed: {e}"),
    })?
    .map_err(|e| IpcFailure {
        message: e.to_string(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::payloads::WatchModePayload;
    use vortyx_engine::ssh::entry::{EntryOrigin, WatchMode};

    fn input(name: &str) -> HostDraftPayload {
        HostDraftPayload {
            name: name.to_string(),
            hostname: "example.com".to_string(),
            user: "root".to_string(),
            port: 22,
            identity_file: None,
            password: None,
            proxy_jump: None,
            tags: vec![],
            notes: None,
            icon: None,
            monitoring: None,
            monitor_port: None,
            local_forwards: vec![],
            tunnel_autostart: false,
            forward_agent: false,
        }
    }

    #[test]
    fn verifies_upsert_appends_a_new_manual_host() {
        let mut hosts = vec![];
        merge_entry(&mut hosts, input("web"), None);
        assert_eq!(hosts.len(), 1);
        assert_eq!(hosts[0].name, "web");
        assert_eq!(hosts[0].source, EntryOrigin::Manual);
    }

    #[test]
    fn verifies_upsert_replaces_editable_fields_in_place() {
        let mut hosts = vec![HostEntry {
            name: "web".to_string(),
            hostname: "old.example.com".to_string(),
            notes: Some("old".to_string()),
            source: EntryOrigin::Manual,
            ..HostEntry::default()
        }];
        let mut edit = input("web");
        edit.hostname = "new.example.com".to_string();
        edit.notes = Some("new".to_string());
        merge_entry(&mut hosts, edit, None);
        assert_eq!(hosts.len(), 1, "edit is in-place, not an append");
        assert_eq!(hosts[0].hostname, "new.example.com");
        assert_eq!(hosts[0].notes.as_deref(), Some("new"));
    }

    #[test]
    fn verifies_upsert_preserves_secrets_and_metadata_the_form_cannot_see() {
        // The edit form is filled from `HostPayload`, which leaves out password/identity/proxy;
        // a blank submission must not erase them, nor the key-setup metadata.
        let mut hosts = vec![HostEntry {
            name: "web".to_string(),
            password: Some("keep-me".to_string()),
            identity_file: Some("/keys/id".to_string()),
            proxy_jump: Some("bastion".to_string()),
            identities_only: true,
            key_setup_date: Some("2026-01-01".to_string()),
            password_auth_disabled: Some(true),
            original_ssh_host: Some("web-old".to_string()),
            source: EntryOrigin::Manual,
            ..HostEntry::default()
        }];
        merge_entry(&mut hosts, input("web"), None);
        let h = &hosts[0];
        assert!(h.identities_only);
        assert_eq!(h.password.as_deref(), Some("keep-me"));
        assert_eq!(h.identity_file.as_deref(), Some("/keys/id"));
        assert_eq!(h.proxy_jump.as_deref(), Some("bastion"));
        assert_eq!(h.key_setup_date.as_deref(), Some("2026-01-01"));
        assert_eq!(h.password_auth_disabled, Some(true));
        assert_eq!(h.original_ssh_host.as_deref(), Some("web-old"));
    }

    #[test]
    fn verifies_adopting_an_ssh_config_host_keeps_its_bastion_and_key() {
        // Editing an import produces a manual copy. `HostPayload` holds neither `proxyJump`
        // nor the identity path, so the form sends both blank — losing them
        // would leave the copy dialling the target address directly.
        let imported = HostEntry {
            name: "internal".to_string(),
            hostname: "10.0.0.9".to_string(),
            proxy_jump: Some("public-proxy".to_string()),
            identity_file: Some("/keys/id_ed25519".to_string()),
            identities_only: true,
            source: EntryOrigin::SshConfig,
            ..HostEntry::default()
        };
        let mut hosts = vec![];
        let mut edit = input("internal");
        edit.notes = Some("adopted".to_string());
        merge_entry(&mut hosts, edit, Some(imported));

        assert_eq!(hosts.len(), 1);
        let h = &hosts[0];
        assert!(
            h.identities_only,
            "the copy would offer every agent key again"
        );
        assert_eq!(
            h.source,
            EntryOrigin::Manual,
            "the copy is what hosts.toml holds"
        );
        assert_eq!(h.proxy_jump.as_deref(), Some("public-proxy"));
        assert_eq!(h.identity_file.as_deref(), Some("/keys/id_ed25519"));
        assert_eq!(h.notes.as_deref(), Some("adopted"));
        assert_eq!(
            h.original_ssh_host.as_deref(),
            Some("internal"),
            "the copy records which import it shadows, so a later rename still hides it"
        );
    }

    #[test]
    fn case_explicit_identity_wins_over_the_imported_one() {
        let imported = HostEntry {
            name: "internal".to_string(),
            identity_file: Some("/keys/from-ssh-config".to_string()),
            source: EntryOrigin::SshConfig,
            ..HostEntry::default()
        };
        let mut hosts = vec![];
        let mut edit = input("internal");
        edit.identity_file = Some("/keys/typed-by-hand".to_string());
        merge_entry(&mut hosts, edit, Some(imported));
        assert_eq!(
            hosts[0].identity_file.as_deref(),
            Some("/keys/typed-by-hand")
        );
    }

    #[test]
    fn verifies_upsert_keeps_a_monitoring_mode_the_payload_left_out() {
        let mut hosts = vec![HostEntry {
            name: "fw".to_string(),
            monitoring: WatchMode::TcpPort,
            monitor_port: Some(8443),
            source: EntryOrigin::Manual,
            ..HostEntry::default()
        }];

        merge_entry(&mut hosts, input("fw"), None);

        // A silent fallback to SSH would begin logging in to a device that the user
        // intentionally placed on a reachability probe.
        assert_eq!(hosts[0].monitoring, WatchMode::TcpPort);
        assert_eq!(hosts[0].monitor_port, Some(8443));
    }

    #[test]
    fn verifies_upsert_applies_a_monitoring_mode_the_payload_carries() {
        let mut hosts = vec![HostEntry {
            name: "fw".to_string(),
            monitoring: WatchMode::TcpPort,
            monitor_port: Some(8443),
            source: EntryOrigin::Manual,
            ..HostEntry::default()
        }];

        let mut back_to_ssh = input("fw");
        back_to_ssh.monitoring = Some(WatchModePayload::Ssh);
        merge_entry(&mut hosts, back_to_ssh, None);

        assert_eq!(hosts[0].monitoring, WatchMode::Ssh);
    }

    #[test]
    fn verifies_upsert_overwrites_a_secret_when_a_new_one_is_provided() {
        let mut hosts = vec![HostEntry {
            name: "web".to_string(),
            password: Some("old".to_string()),
            source: EntryOrigin::Manual,
            ..HostEntry::default()
        }];
        let mut edit = input("web");
        edit.password = Some("rotated".to_string());
        merge_entry(&mut hosts, edit, None);
        assert_eq!(hosts[0].password.as_deref(), Some("rotated"));
    }

    #[test]
    fn verifies_remove_drops_only_the_named_host() {
        let mut hosts = vec![
            HostEntry {
                name: "a".to_string(),
                ..HostEntry::default()
            },
            HostEntry {
                name: "b".to_string(),
                ..HostEntry::default()
            },
        ];
        drop_entry(&mut hosts, "a");
        assert_eq!(hosts.len(), 1);
        assert_eq!(hosts[0].name, "b");
    }

    #[test]
    fn verifies_remove_is_a_no_op_for_a_missing_name() {
        // A name from the SSH config (not in hosts.toml) or one that is already gone alters
        // nothing — the desired end state is already in place.
        let mut hosts = vec![HostEntry {
            name: "a".to_string(),
            ..HostEntry::default()
        }];
        drop_entry(&mut hosts, "ghost");
        assert_eq!(hosts.len(), 1);
        assert_eq!(hosts[0].name, "a");
    }

    #[test]
    fn verifies_upsert_takes_forwards_and_autostart_from_the_form() {
        // The form contains both, so an edit overwrites them entirely — emptying the list
        // must empty it, rather than revert to the stored rules.
        let mut hosts = vec![HostEntry {
            name: "nas".to_string(),
            local_forwards: vec!["9443:localhost:9443".parse().expect("rule")],
            tunnel_autostart: true,
            ..HostEntry::default()
        }];
        merge_entry(&mut hosts, input("nas"), None);
        assert!(hosts[0].local_forwards.is_empty());
        assert!(!hosts[0].tunnel_autostart);
    }

    #[test]
    fn verifies_upsert_takes_agent_forwarding_from_the_form() {
        // It is on the form, so turning it off has to turn it off.
        let mut hosts = vec![HostEntry {
            name: "lab".to_string(),
            forward_agent: true,
            ..HostEntry::default()
        }];
        merge_entry(&mut hosts, input("lab"), None);
        assert!(!hosts[0].forward_agent);

        let mut on = input("lab");
        on.forward_agent = true;
        merge_entry(&mut hosts, on, None);
        assert!(hosts[0].forward_agent);
    }
}
