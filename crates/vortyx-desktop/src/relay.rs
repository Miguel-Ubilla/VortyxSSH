//! Core-event bridge: a single long-lived task drains the shared engine channel and maps
//! each `EngineEvent` onto a typed IPC event. Status, metrics and discovered services land
//! here; the raw PTY byte stream travels over its own forwarder (`pump_shell_output`) into
//! the per-session channels, and the PTY exit is passed on to that forwarder so the last
//! output of a session is routed first.

use std::collections::HashSet;

use tauri::{AppHandle, Manager};
use tauri_specta::Event;
use tokio::sync::mpsc;
use vortyx_engine::notices::{EngineEvent, SessionId};

use crate::payloads::{DirItemPayload, ForwardStatePayload, TransferTickPayload};
use crate::runtime::AppRuntime;
use crate::signals;

pub async fn pump_engine_events(
    app: AppHandle,
    mut rx: mpsc::Receiver<EngineEvent>,
    exits: mpsc::Sender<SessionId>,
) {
    while let Some(event) = rx.recv().await {
        // A match with an explicit ignore arm, extended one variant per slice.
        match event {
            EngineEvent::LinkStateChanged(host_name, status) => {
                let _ = signals::LinkStateChanged {
                    host_name,
                    status: (&status).into(),
                }
                .emit(&app);
            }
            EngineEvent::MetricsSampled(host_name, metrics) => {
                let _ = signals::SampleArrived {
                    host_name,
                    metrics: (&metrics).into(),
                }
                .emit(&app);
            }
            EngineEvent::ServiceScanDone(host_name, services) => {
                let _ = signals::ServicesFound {
                    host_name,
                    services: services
                        .iter()
                        .map(crate::payloads::FoundServicePayload::from)
                        .collect(),
                }
                .emit(&app);
            }
            EngineEvent::ServiceScanFailed(host_name, message) => {
                let _ = signals::ServiceScanFailed { host_name, message }.emit(&app);
            }
            EngineEvent::ForwardStateChanged(host_name, status) => {
                let status = ForwardStatePayload::from(&status);
                app.state::<AppRuntime>()
                    .forward_state_changed(&host_name, &status, || {
                        let _ = signals::ForwardStateChanged {
                            host_name: host_name.clone(),
                            status: status.clone(),
                        }
                        .emit(&app);
                    });
            }
            EngineEvent::Fault(message) => {
                let _ = signals::FaultRaised { message }.emit(&app);
            }
            EngineEvent::PassphraseNeeded {
                host_name,
                key_path,
            } => {
                let _ = signals::PassphraseNeeded {
                    host_name,
                    key_path,
                }
                .emit(&app);
            }
            EngineEvent::SecretNeeded {
                request_id,
                host_name,
                login,
                retry,
                new_host_key,
            } => {
                let _ = signals::PasswordNeeded {
                    request_id,
                    host_name,
                    login,
                    retry,
                    new_host_key,
                }
                .emit(&app);
            }
            // Remote shell exit / dropped connection. The core put the last bytes of the session on
            // the raw tap before this, so the forwarder of the tap closes the tab after them.
            EngineEvent::ShellClosed(inner_id) => {
                let _ = exits.send(inner_id).await;
            }
            // Auto key-setup: `begin_provision` drives the core and reports these over the shared
            // engine channel; the host name identifies the run.
            event @ (EngineEvent::ProvisionProgress(..)
            | EngineEvent::ProvisionDone(..)
            | EngineEvent::ProvisionPartial(..)
            | EngineEvent::ProvisionFailed(..)
            | EngineEvent::ProvisionFailedUnsafe(..)
            | EngineEvent::ProvisionRolledBack(..)) => {
                if let Some(outbound) = provision_to_wire(event) {
                    outbound.dispatch(&app);
                }
            }
            // A newer release found by the startup check → shown in the update banner.
            EngineEvent::ReleaseFound(info) => {
                let _ = signals::ReleaseAvailable {
                    info: (&info).into(),
                }
                .emit(&app);
            }
            // Other variants get mapped once their producers start. `InventoryLoaded` is emitted
            // directly by its command, SFTP results by the per-session forwarder, and `ShellOutput`
            // has been superseded by the raw tap.
            _ => {}
        }
    }
}

/// A typed key-setup IPC event, ready for emission.
#[derive(Debug)]
enum ProvisionWire {
    Step(signals::ProvisionProgressed),
    Done(signals::ProvisionFinished),
    Aborted(signals::ProvisionFailed),
    Reverted(signals::ProvisionRolledBack),
}

impl ProvisionWire {
    fn dispatch(self, app: &AppHandle) {
        let _ = match self {
            ProvisionWire::Step(e) => e.emit(app),
            ProvisionWire::Done(e) => e.emit(app),
            ProvisionWire::Aborted(e) => e.emit(app),
            ProvisionWire::Reverted(e) => e.emit(app),
        };
    }
}

/// Maps a core key-setup event onto its IPC event: the partial and unsafe variants share
/// the complete / failed events, distinguished by their flag.
fn provision_to_wire(event: EngineEvent) -> Option<ProvisionWire> {
    let complete = |host_name, key_path: std::path::PathBuf, password_off| {
        ProvisionWire::Done(signals::ProvisionFinished {
            host_name,
            key_path: key_path.to_string_lossy().to_string(),
            password_off,
        })
    };
    let failed = |host_name, error, password_may_be_off| {
        ProvisionWire::Aborted(signals::ProvisionFailed {
            host_name,
            error,
            password_may_be_off,
        })
    };
    Some(match event {
        EngineEvent::ProvisionProgress(host_name, step) => {
            ProvisionWire::Step(signals::ProvisionProgressed {
                host_name,
                step: step.into(),
            })
        }
        EngineEvent::ProvisionDone(host_name, key_path) => complete(host_name, key_path, true),
        EngineEvent::ProvisionPartial(host_name, key_path) => complete(host_name, key_path, false),
        EngineEvent::ProvisionFailed(host_name, error) => failed(host_name, error, false),
        EngineEvent::ProvisionFailedUnsafe(host_name, error) => failed(host_name, error, true),
        EngineEvent::ProvisionRolledBack(host_name, result) => {
            ProvisionWire::Reverted(signals::ProvisionRolledBack { host_name, result })
        }
        _ => return None,
    })
}

/// Written beneath a session's last output when it ends: dim, then the cursor hidden and
/// any mouse reporting that the dead app left enabled switched off, so a drag selects text.
const EXIT_BANNER: &[u8] = b"\r\n\x1b[2m[Connection closed. Press Enter to close this tab.]\x1b[0m\
    \x1b[?25l\x1b[?9;1000;1002;1003l";

/// Drains the PTY raw-output tap and demultiplexes each chunk into the channel of its tab,
/// keyed by the inner PTY id of the core; closes a tab once its session exits. Spawned
/// once at startup.
pub async fn pump_shell_output(
    app: AppHandle,
    raw_rx: mpsc::Receiver<(SessionId, Vec<u8>)>,
    exit_rx: mpsc::Receiver<SessionId>,
) {
    ShellRelay::create(TauriOutlet(app))
        .drive(raw_rx, exit_rx)
        .await;
}

/// Destination of [`ShellRelay`] deliveries: the channels of the tabs and the exit event.
trait ShellOutlet {
    /// Sends a chunk to its tab; `false` when no tab is open for `inner`.
    fn deliver(&mut self, inner: SessionId, bytes: Vec<u8>) -> bool;
    /// Removes the routing of an ended session: its public id, or `None` if the user had
    /// closed the tab beforehand.
    fn notify_end(&mut self, inner: SessionId) -> Option<SessionId>;
    /// Notifies the frontend that the session of the tab ended.
    fn banner(&mut self, session_id: SessionId, had_output: bool);
}

struct TauriOutlet(AppHandle);

impl ShellOutlet for TauriOutlet {
    fn deliver(&mut self, inner: SessionId, bytes: Vec<u8>) -> bool {
        self.0.state::<AppRuntime>().push_shell_output(inner, bytes)
    }

    fn notify_end(&mut self, inner: SessionId) -> Option<SessionId> {
        self.0.state::<AppRuntime>().shell_ended(inner)
    }

    fn banner(&mut self, session_id: SessionId, had_output: bool) {
        let _ = signals::ShellEnded {
            session_id,
            had_output,
        }
        .emit(&self.0);
    }
}

/// Keeps the output of each session ahead of its exit, and tracks which sessions displayed
/// anything: only those keep their tab.
struct ShellRelay<S> {
    sink: S,
    /// Inner ids whose output got to an open tab.
    spoke: HashSet<SessionId>,
}

impl<S: ShellOutlet> ShellRelay<S> {
    fn create(sink: S) -> Self {
        Self {
            sink,
            spoke: HashSet::new(),
        }
    }

    /// The core puts the bytes of a session on the tap before it reports the exit, so whatever
    /// the tap holds when an exit arrives is routed first. Only that much: a tab streaming
    /// nonstop must not hold back the exits of other tabs.
    async fn drive(
        &mut self,
        mut raw_rx: mpsc::Receiver<(SessionId, Vec<u8>)>,
        mut exit_rx: mpsc::Receiver<SessionId>,
    ) {
        loop {
            tokio::select! {
                Some((inner, bytes)) = raw_rx.recv() => self.relay_output(inner, bytes),
                Some(inner) = exit_rx.recv() => self.end_after_output(&mut raw_rx, inner).await,
                else => break,
            }
        }
    }

    /// Routes what the tap holds at this moment, then ends `inner`.
    async fn end_after_output(
        &mut self,
        raw_rx: &mut mpsc::Receiver<(SessionId, Vec<u8>)>,
        inner: SessionId,
    ) {
        // `len` also counts a send that is still mid-write, which `recv` awaits without blocking
        // the runtime thread (`try_recv` would park it).
        for _ in 0..raw_rx.len() {
            let Some((inner, bytes)) = raw_rx.recv().await else {
                break;
            };
            self.relay_output(inner, bytes);
        }
        self.relay_exit(inner);
    }

    fn relay_output(&mut self, inner: SessionId, bytes: Vec<u8>) {
        if self.sink.deliver(inner, bytes) {
            self.spoke.insert(inner);
        }
    }

    fn relay_exit(&mut self, inner: SessionId) {
        let had_output = self.spoke.remove(&inner);
        if had_output {
            self.sink.deliver(inner, EXIT_BANNER.to_vec());
        }
        if let Some(public) = self.sink.notify_end(inner) {
            self.sink.banner(public, had_output);
        }
    }
}

/// A typed SFTP event stamped with the id of the session that owns it, ready for emission.
/// Built by [`files_to_wire`] so that per-session routing remains pure and unit-testable.
enum FilesWire {
    Attached(signals::FilesConnected),
    Listed(signals::FilesListed),
    Finished(signals::FilesOpFinished),
    Detached(signals::FilesDisconnected),
    Peeked(signals::FilePeek),
    Tick(signals::TransferTick),
}

impl FilesWire {
    fn dispatch(self, app: &AppHandle) {
        let _ = match self {
            FilesWire::Attached(e) => e.emit(app),
            FilesWire::Listed(e) => e.emit(app),
            FilesWire::Finished(e) => e.emit(app),
            FilesWire::Detached(e) => e.emit(app),
            FilesWire::Peeked(e) => e.emit(app),
            FilesWire::Tick(e) => e.emit(app),
        };
    }
}

/// Stamps a core SFTP event with `session_id` (its resolved owner) and maps it onto a typed
/// IPC event. `None` for a variant that never goes over a per-session SFTP channel. Pure:
/// the session id is taken from the owner of the channel, never from the (absent) event
/// field — which is what makes two tabs listing the same path resolve to distinct
/// sessions.
fn files_to_wire(session_id: SessionId, event: EngineEvent) -> Option<FilesWire> {
    Some(match event {
        EngineEvent::FilesLinkUp { host_name } => FilesWire::Attached(signals::FilesConnected {
            session_id,
            host_name,
        }),
        EngineEvent::RemoteDirListed { path, entries } => FilesWire::Listed(signals::FilesListed {
            session_id,
            path,
            entries: entries.iter().map(DirItemPayload::from).collect(),
        }),
        EngineEvent::FileOpFinished { result } => {
            let (ok, error) = match result {
                Ok(()) => (true, None),
                Err(message) => (false, Some(message)),
            };
            FilesWire::Finished(signals::FilesOpFinished {
                session_id,
                ok,
                error,
            })
        }
        EngineEvent::FilesLinkDown { reason } => {
            FilesWire::Detached(signals::FilesDisconnected { session_id, reason })
        }
        EngineEvent::PeekReady { path, content } => FilesWire::Peeked(signals::FilePeek {
            session_id,
            path,
            content,
        }),
        EngineEvent::TransferAdvanced(transfer_id, done, total) => {
            FilesWire::Tick(signals::TransferTick(TransferTickPayload {
                session_id,
                transfer_id,
                done,
                total,
            }))
        }
        // Never produced on a per-session SFTP channel (`FilesWorkerReady` has no per-session form).
        _ => return None,
    })
}

/// Per-session SFTP forwarder: drains the dedicated core-event channel of a tab, stamps each
/// event with the `session_id` of the tab, and emits the typed IPC event. Transfer progress
/// is attributed to its owner through `transfer_owner` (the session of the GUI-allocated
/// transfer id). Ends when the core task drops its sender.
pub async fn pump_files_events(
    app: AppHandle,
    session_id: SessionId,
    mut rx: mpsc::Receiver<EngineEvent>,
) {
    while let Some(event) = rx.recv().await {
        // The owner of a transfer comes from `transfer_owner`; every other event is stamped with
        // the own session of this forwarder.
        let owner = match &event {
            EngineEvent::TransferAdvanced(transfer_id, _, _) => app
                .state::<AppRuntime>()
                .transfer_owner(*transfer_id)
                .unwrap_or(session_id),
            _ => session_id,
        };
        if let Some(outbound) = files_to_wire(owner, event) {
            outbound.dispatch(&app);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use vortyx_engine::ssh::files::DirItem;

    #[derive(Debug, PartialEq)]
    enum Delivered {
        Output(SessionId, Vec<u8>),
        Exited(SessionId, bool),
    }

    /// Open tabs keyed by inner id (-> public id) together with everything delivered to them.
    struct Tabs {
        open: HashMap<SessionId, SessionId>,
        log: Vec<Delivered>,
    }

    impl ShellOutlet for Tabs {
        fn deliver(&mut self, inner: SessionId, bytes: Vec<u8>) -> bool {
            let open = self.open.contains_key(&inner);
            if open {
                self.log.push(Delivered::Output(inner, bytes));
            }
            open
        }

        fn notify_end(&mut self, inner: SessionId) -> Option<SessionId> {
            self.open.remove(&inner)
        }

        fn banner(&mut self, session_id: SessionId, had_output: bool) {
            self.log.push(Delivered::Exited(session_id, had_output));
        }
    }

    fn router(open: &[(SessionId, SessionId)]) -> ShellRelay<Tabs> {
        ShellRelay::create(Tabs {
            open: open.iter().copied().collect(),
            log: Vec::new(),
        })
    }

    fn output(inner: SessionId, text: &str) -> Delivered {
        Delivered::Output(inner, text.as_bytes().to_vec())
    }

    // A server that refuses the shell explains why in the last chunk of the session, which
    // must reach the tab before the exit removes the routing of the tab.
    #[tokio::test]
    async fn case_sessions_last_output_is_routed_before_its_exit() {
        let (raw_tx, mut raw_rx) = mpsc::channel(8);
        for chunk in ["Permission denied", ", please try again."] {
            raw_tx.try_send((1, chunk.as_bytes().to_vec())).unwrap();
        }

        let mut router = router(&[(1, 11)]);
        router.end_after_output(&mut raw_rx, 1).await;

        let end_line = Delivered::Output(1, EXIT_BANNER.to_vec());
        assert_eq!(
            router.sink.log,
            [
                output(1, "Permission denied"),
                output(1, ", please try again."),
                end_line,
                Delivered::Exited(11, true),
            ]
        );
        assert!(router.sink.open.is_empty(), "routing dropped");
        assert!(router.spoke.is_empty(), "nothing kept per session");
    }

    #[test]
    fn case_session_that_never_spoke_ends_without_the_end_line() {
        let mut router = router(&[(2, 12)]);
        router.relay_exit(2);
        assert_eq!(router.sink.log, [Delivered::Exited(12, false)]);
    }

    // `shell_detach` removes the routing first, so the exit that follows finds no tab.
    #[test]
    fn case_tab_the_user_closed_gets_no_end_line_and_no_event() {
        let mut router = router(&[(3, 13)]);
        router.relay_output(3, b"$ ".to_vec());
        router.sink.open.remove(&3);
        router.relay_exit(3);
        assert_eq!(router.sink.log, [output(3, "$ ")]);
        assert!(router.spoke.is_empty());
    }

    #[test]
    fn verifies_output_nobody_took_does_not_count() {
        let mut router = router(&[(5, 15)]);
        router.relay_output(4, b"stray".to_vec());
        assert!(router.spoke.is_empty());
        // The exit of another session leaves the output and state of this one untouched.
        router.relay_output(5, b"up".to_vec());
        router.relay_exit(4);
        assert_eq!(router.sink.log, [output(5, "up")]);
        assert!(router.spoke.contains(&5));
    }

    fn file(name: &str) -> DirItem {
        DirItem {
            name: name.to_string(),
            path: format!("/srv/{name}"),
            size: 0,
            is_dir: false,
            modified: None,
        }
    }

    // Two tabs listing the SAME path resolve to DISTINCT sessions — the id is taken from the
    // owner of the channel, not from the (absent) event field (/).
    #[test]
    fn verifies_same_path_listing_stamps_distinct_sessions() {
        let listing = || EngineEvent::RemoteDirListed {
            path: "/srv".to_string(),
            entries: vec![file("a")],
        };
        match (
            files_to_wire(1, listing()).unwrap(),
            files_to_wire(2, listing()).unwrap(),
        ) {
            (FilesWire::Listed(a), FilesWire::Listed(b)) => {
                assert_eq!(a.path, b.path, "same remote path");
                assert_eq!(a.session_id, 1);
                assert_eq!(b.session_id, 2, "distinct sessions");
                assert_eq!(a.entries.len(), 1);
                assert_eq!(a.entries[0].name, "a");
            }
            _ => panic!("expected DirListed for both"),
        }
    }

    #[test]
    fn verifies_connected_is_stamped_with_the_owning_session() {
        match files_to_wire(
            5,
            EngineEvent::FilesLinkUp {
                host_name: "web-1".to_string(),
            },
        )
        .unwrap()
        {
            FilesWire::Attached(e) => {
                assert_eq!(e.session_id, 5);
                assert_eq!(e.host_name, "web-1");
            }
            _ => panic!("expected Connected"),
        }
    }

    #[test]
    fn verifies_progress_carries_the_resolved_owner_and_transfer_id() {
        match files_to_wire(7, EngineEvent::TransferAdvanced(42, 512, 2048)).unwrap() {
            FilesWire::Tick(signals::TransferTick(payload)) => {
                assert_eq!(payload.session_id, 7);
                assert_eq!(payload.transfer_id, 42);
                assert_eq!((payload.done, payload.total), (512, 2048));
            }
            _ => panic!("expected Progress"),
        }
    }

    #[test]
    fn verifies_op_done_flattens_ok_and_error() {
        match files_to_wire(1, EngineEvent::FileOpFinished { result: Ok(()) }).unwrap() {
            FilesWire::Finished(e) => {
                assert!(e.ok);
                assert!(e.error.is_none());
            }
            _ => panic!("expected OpDone"),
        }
        match files_to_wire(
            1,
            EngineEvent::FileOpFinished {
                result: Err("permission denied".to_string()),
            },
        )
        .unwrap()
        {
            FilesWire::Finished(e) => {
                assert!(!e.ok);
                assert_eq!(e.error.as_deref(), Some("permission denied"));
            }
            _ => panic!("expected OpDone"),
        }
    }

    #[test]
    fn verifies_unrelated_variants_never_map_to_an_sftp_event() {
        // A terminal render-nudge would never get here, but the catch-all keeps the forwarder
        // robust and the match exhaustive without inventing an event.
        assert!(files_to_wire(1, EngineEvent::ShellOutput(3)).is_none());
    }

    /// The wire payload of a key-setup event, as JSON.
    fn provision_json(event: EngineEvent) -> serde_json::Value {
        match provision_to_wire(event).expect("a key-setup event") {
            ProvisionWire::Step(e) => serde_json::to_value(e),
            ProvisionWire::Done(e) => serde_json::to_value(e),
            ProvisionWire::Aborted(e) => serde_json::to_value(e),
            ProvisionWire::Reverted(e) => serde_json::to_value(e),
        }
        .expect("serialise")
    }

    #[test]
    fn verifies_key_setup_outcomes_carry_the_password_state() {
        let key = std::path::PathBuf::from("/k/vtx_web_ed25519");
        assert_eq!(
            provision_json(EngineEvent::ProvisionDone("web".into(), key.clone())),
            serde_json::json!({
                "hostName": "web", "keyPath": "/k/vtx_web_ed25519", "passwordOff": true
            })
        );
        assert_eq!(
            provision_json(EngineEvent::ProvisionPartial("web".into(), key))["passwordOff"],
            false
        );
        assert_eq!(
            provision_json(EngineEvent::ProvisionFailed("web".into(), "boom".into())),
            serde_json::json!({ "hostName": "web", "error": "boom", "passwordMayBeOff": false })
        );
        assert_eq!(
            provision_json(EngineEvent::ProvisionFailedUnsafe(
                "web".into(),
                "boom".into()
            ))["passwordMayBeOff"],
            true
        );
        assert_eq!(
            provision_json(EngineEvent::ProvisionRolledBack(
                "web".into(),
                "restored".into()
            )),
            serde_json::json!({ "hostName": "web", "result": "restored" })
        );
        assert!(provision_to_wire(EngineEvent::Fault("x".into())).is_none());
    }
}
