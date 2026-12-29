//! Command for the automatic SSH key setup. `begin_provision` opens a password session,
//! runs `provision_detailed`, and reports progress plus the terminal outcome as
//! `EngineEvent::KeySetup*` on the shared engine channel — the bridge translates those
//! into `key-setup-*` IPC events. When the key works, it is written back to the manual
//! host in `hosts.toml`, so that a later `rescan_inventory` updates
//! `hasKey`/`passwordAuthDisabled` on the card. If a failure may have left password
//! login disabled, only the tested key is saved.

use std::path::Path;

use tauri::{AppHandle, Manager, State};
use tokio::sync::mpsc;

use vortyx_engine::config::{read_inventory, write_inventory};
use vortyx_engine::notices::EngineEvent;
use vortyx_engine::ssh::entry::HostEntry;
use vortyx_engine::ssh::provision::{
    KeyAlgorithm, ProvisionPhase, ProvisionReport, ProvisionStage, provision_detailed,
};
use vortyx_engine::ssh::remote::RemoteSession;

use crate::fault::IpcFailure;
use crate::runtime::AppRuntime;

/// Kicks off the automatic key setup for `host_name`. Fire-and-forget: the flow
/// executes in a background task and reports through `key-setup-*` events, following the
/// core's own model. The full host record (secrets included) is resolved on the
/// backend side. Only one run at a time: an unknown host, or a run that is already in flight, is
/// the synchronous error, so two runs never race over a `hosts.toml` write.
#[tauri::command]
#[specta::specta]
pub fn begin_provision(
    app: AppHandle,
    state: State<'_, AppRuntime>,
    host_name: String,
) -> Result<(), IpcFailure> {
    let host = state.entry_named(&host_name).ok_or_else(|| IpcFailure {
        message: format!("unknown host '{host_name}'"),
    })?;
    state
        .try_begin_provision(&host_name)
        .map_err(|message| IpcFailure { message })?;
    tauri::async_runtime::spawn(drive_provision(app, host, state.bus()));
    Ok(())
}

/// Frees the single key-setup slot on drop, so it is released however the spawned task
/// exits — a normal outcome or a panic in the core connect/setup path — and future
/// key-setups never get stuck.
struct ProvisionGuard(AppHandle);

impl Drop for ProvisionGuard {
    fn drop(&mut self) {
        self.0.state::<AppRuntime>().end_provision();
    }
}

/// The background flow: relay each step as `ProvisionProgress`, connect with the
/// password, run `provision_detailed`, then map the final state to exactly one terminal
/// event (`ProvisionDone`, `ProvisionPartial`, `ProvisionRolledBack`, `ProvisionFailed`
/// or `ProvisionFailedUnsafe`).
async fn drive_provision(app: AppHandle, host: HostEntry, engine_tx: mpsc::Sender<EngineEvent>) {
    // Releases the slot on every return path, unwinding included (see `ProvisionGuard`).
    let _slot = ProvisionGuard(app);

    // Move everything from the core's per-step channel onto the shared engine channel,
    // labelling each step with the host name (the core's `Sender<KeySetupStep>` has no host).
    let (progress_tx, mut progress_rx) = mpsc::channel::<ProvisionStage>(8);
    let step_tx = engine_tx.clone();
    let step_host = host.name.clone();
    let drainer = tokio::spawn(async move {
        while let Some(step) = progress_rx.recv().await {
            let _ = step_tx
                .send(EngineEvent::ProvisionProgress(step_host.clone(), step))
                .await;
        }
    });

    let session = match RemoteSession::establish(&host).await {
        Ok(session) => session,
        Err(e) => {
            let _ = engine_tx
                .send(EngineEvent::ProvisionFailed(
                    host.name.clone(),
                    format!("Connection failed: {e}"),
                ))
                .await;
            return;
        }
    };

    let result =
        provision_detailed(&host, &session, KeyAlgorithm::Ed25519, Some(progress_tx)).await;
    session.hang_up().await;
    // The core has dropped its sender; wait for the queued steps to finish so none
    // arrives after the outcome.
    let _ = drainer.await;

    // Persist BEFORE emitting, so that the frontend's reload picks it up.
    if let Some(write) = plan_persist(&result) {
        store_key_outcome(&host.name, &result.key_path, write).await;
    }
    let _ = engine_tx.send(outcome_to_event(host.name, result)).await;
}

/// Data that a finished run writes to the manual host.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum KeyPersist {
    /// The key works: identity, setup date, and the state of password login.
    Installed { password_disabled: bool },
    /// A failed run that might have disabled password login: just the tested key, so
    /// the next connection can still get in. Password and setup state remain unchanged.
    IdentityPinned,
}

fn plan_persist(result: &ProvisionReport) -> Option<KeyPersist> {
    match result.state {
        ProvisionPhase::Success => Some(KeyPersist::Installed {
            password_disabled: true,
        }),
        ProvisionPhase::PartialSuccess => Some(KeyPersist::Installed {
            password_disabled: false,
        }),
        ProvisionPhase::RolledBack => None,
        // The core reports may-be-off only once the key has passed its verify step.
        _ if result.password_may_be_off && !result.key_path.as_os_str().is_empty() => {
            Some(KeyPersist::IdentityPinned)
        }
        _ => None,
    }
}

/// Single terminal event emitted for a finished run.
fn outcome_to_event(host_name: String, result: ProvisionReport) -> EngineEvent {
    let error = result
        .error_message
        .unwrap_or_else(|| "Key setup failed.".to_string());
    match result.state {
        ProvisionPhase::Success => EngineEvent::ProvisionDone(host_name, result.key_path),
        ProvisionPhase::PartialSuccess => EngineEvent::ProvisionPartial(host_name, result.key_path),
        ProvisionPhase::RolledBack => EngineEvent::ProvisionRolledBack(host_name, error),
        _ if result.password_may_be_off => EngineEvent::ProvisionFailedUnsafe(host_name, error),
        _ => EngineEvent::ProvisionFailed(host_name, error),
    }
}

/// Stores the generated key on the manual host in `hosts.toml`. `Installed` sets
/// `identity_file` + `key_setup_date` and records whether password auth was disabled;
/// the stored password is dropped only in that case (key auth supersedes it, and the
/// server would refuse it anyway). `IdentityPinned` sets only `identity_file`. Just
/// manual hosts live in `hosts.toml`, so a name from the SSH config does nothing.
/// Best-effort: the outcome event is fired regardless, and this is awaited so that a
/// subsequent `rescan_inventory` sees the write (no read/write race).
async fn store_key_outcome(host_name: &str, key_path: &Path, write: KeyPersist) {
    let name = host_name.to_string();
    let key_path = key_path.to_string_lossy().to_string();
    let _ = tauri::async_runtime::spawn_blocking(move || -> Option<()> {
        let mut hosts = read_inventory().ok()?;
        let host = hosts.iter_mut().find(|h| h.name == name)?;
        host.identity_file = Some(key_path);
        if let KeyPersist::Installed { password_disabled } = write {
            host.key_setup_date = Some(chrono::Utc::now().to_rfc3339());
            host.password_auth_disabled = Some(password_disabled);
            if password_disabled {
                host.password = None;
            }
        }
        write_inventory(&hosts).ok()
    })
    .await;
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn result(state: ProvisionPhase, password_may_be_off: bool) -> ProvisionReport {
        ProvisionReport {
            key_path: PathBuf::from("/k/vtx_web_ed25519"),
            state,
            error_message: Some("boom".to_string()),
            password_may_be_off,
        }
    }

    #[test]
    fn case_each_outcome_maps_to_its_terminal_event() {
        let ev = |state, off| outcome_to_event("web".to_string(), result(state, off));
        assert!(matches!(
            ev(ProvisionPhase::Success, false),
            EngineEvent::ProvisionDone(h, p) if h == "web" && p.ends_with("vtx_web_ed25519")
        ));
        assert!(matches!(
            ev(ProvisionPhase::PartialSuccess, false),
            EngineEvent::ProvisionPartial(h, _) if h == "web"
        ));
        assert!(matches!(
            ev(ProvisionPhase::RolledBack, false),
            EngineEvent::ProvisionRolledBack(_, r) if r == "boom"
        ));
        assert!(matches!(
            ev(ProvisionPhase::FailedSafe, false),
            EngineEvent::ProvisionFailed(_, e) if e == "boom"
        ));
        // Either a rollback that failed or a disable step that got no answer.
        assert!(matches!(
            ev(ProvisionPhase::NeedsRollback, true),
            EngineEvent::ProvisionFailedUnsafe(_, e) if e == "boom"
        ));
        assert!(matches!(
            ev(ProvisionPhase::FailedSafe, true),
            EngineEvent::ProvisionFailedUnsafe(..)
        ));
    }

    #[test]
    fn case_each_outcome_writes_what_it_proved() {
        let write = |state, off| plan_persist(&result(state, off));
        assert_eq!(
            write(ProvisionPhase::Success, false),
            Some(KeyPersist::Installed {
                password_disabled: true
            })
        );
        assert_eq!(
            write(ProvisionPhase::PartialSuccess, false),
            Some(KeyPersist::Installed {
                password_disabled: false
            })
        );
        // May be off: store the tested key for "Open terminal" to use, and nothing else.
        assert_eq!(
            write(ProvisionPhase::NeedsRollback, true),
            Some(KeyPersist::IdentityPinned)
        );
        assert_eq!(
            write(ProvisionPhase::FailedSafe, true),
            Some(KeyPersist::IdentityPinned)
        );
        assert_eq!(write(ProvisionPhase::FailedSafe, false), None);
        assert_eq!(write(ProvisionPhase::RolledBack, false), None);

        // No key was created: there is nothing to store.
        let mut keyless = result(ProvisionPhase::FailedSafe, true);
        keyless.key_path = PathBuf::new();
        assert_eq!(plan_persist(&keyless), None);
    }
}
