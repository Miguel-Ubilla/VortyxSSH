//! State managed by the backend. It contains the host cache, the
//! metrics/status poller, the PTY manager (including the raw-byte tap), the
//! terminal channels of each session, and the session registry mapping public ids onto
//! the core's inner handles. The bridge is fed by the shared engine channel.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Mutex, RwLock};
use std::time::Duration;

use tauri::ipc::Channel;
use tokio::sync::mpsc;
use vortyx_engine::notices::{EngineEvent, SessionId, TransferKey};
use vortyx_engine::ssh::entry::HostEntry;
use vortyx_engine::ssh::files::{FilesOrder, FilesWorker};
use vortyx_engine::ssh::forwarding::ForwardSupervisor;
use vortyx_engine::ssh::scheduler::MetricsScheduler;
use vortyx_engine::ssh::shell::ShellRegistry;

use crate::payloads::{ForwardStatePayload, HostPayload, ShellChunk};

/// Default interval between metric polls. The UI may ask for quicker refreshes beyond it.
const SAMPLE_PERIOD: Duration = Duration::from_secs(30);

/// Translates the **public** session ids seen by the frontend into the core's **inner**
/// handles, and the other way round for terminals (the bridge tags `terminal-exited` with the
/// inner PTY id). Using one monotonic id space guarantees that terminal and SFTP ids
/// never collide in the frontend.
#[derive(Default)]
pub struct IdLedger {
    next: SessionId,
    pty_by_public: HashMap<SessionId, SessionId>,
    public_by_pty: HashMap<SessionId, SessionId>,
}

impl IdLedger {
    /// Hand out a new public id from the shared monotonic space. SFTP
    /// sessions call this directly — they are indexed by their public id, without any inner
    /// mapping — so terminal and SFTP ids can never clash in the frontend.
    pub fn mint_id(&mut self) -> SessionId {
        self.next += 1;
        self.next
    }

    /// Hand out a new public id for a terminal that is backed by the PTY inner id `inner`.
    pub fn bind_shell(&mut self, inner: SessionId) -> SessionId {
        let public = self.mint_id();
        self.pty_by_public.insert(public, inner);
        self.public_by_pty.insert(inner, public);
        public
    }

    /// PTY inner id that belongs to a public id (command → core), provided the session is live.
    pub fn inner_of(&self, public: SessionId) -> Option<SessionId> {
        self.pty_by_public.get(&public).copied()
    }

    /// Remove a terminal through its public id (closed by the user), giving back its inner id.
    pub fn release_public(&mut self, public: SessionId) -> Option<SessionId> {
        let inner = self.pty_by_public.remove(&public)?;
        self.public_by_pty.remove(&inner);
        Some(inner)
    }

    /// Remove a terminal through its inner id (remote exit), giving back its public id.
    pub fn release_inner(&mut self, inner: SessionId) -> Option<SessionId> {
        let public = self.public_by_pty.remove(&inner)?;
        self.pty_by_public.remove(&public);
        Some(public)
    }
}

pub struct AppRuntime {
    /// Host list kept in cache, converted to `HostPayload` when `fetch_inventory` needs it.
    hosts: RwLock<Vec<HostEntry>>,
    /// Poller for metrics/status/discovery; swapped out on reload, dropped on exit.
    poll: Mutex<Option<MetricsScheduler>>,
    /// Every terminal session; built together with the raw-byte tap.
    pty: Mutex<ShellRegistry>,
    /// Routing of terminal output: PTY inner id -> frontend channel of that tab.
    term_channels: Mutex<HashMap<SessionId, Channel<ShellChunk>>>,
    /// A single SFTP manager for each tab, indexed by its public session id.
    sftp: Mutex<HashMap<SessionId, FilesWorker>>,
    /// Routing of SFTP progress: transfer id allocated by the GUI -> session that owns it.
    transfer_owner: Mutex<HashMap<TransferKey, SessionId>>,
    /// Monotonic counter that supplies the transfer ids allocated by the GUI.
    next_transfer_id: AtomicU64,
    /// One-shot latch that makes the startup update check run a single time, at the frontend's
    /// first `rescan_inventory` — that is, only once its event bridge is listening.
    update_check_started: AtomicBool,
    /// Host that currently has a key-setup in progress, if there is one. Only one run at a time —
    /// a second run would race with another `hosts.toml` write and clobber the progress panel.
    key_setup: Mutex<Option<String>>,
    /// Mapping between public id <-> inner handle for every session.
    sessions: Mutex<IdLedger>,
    /// Port-forwarding tunnel of every host. In contrast to the pollers it is never rebuilt on
    /// reload — doing so would drop live tunnels at each save — only reconciled.
    tunnels: Mutex<ForwardSupervisor>,
    /// One-shot latch that makes tunnels autostart a single time, at the first host load that
    /// succeeds.
    tunnels_autostarted: AtomicBool,
    /// Latest status of each tunnel that has not stopped, replayed to a
    /// frontend that reloads while its tunnels carry on running.
    tunnel_statuses: Mutex<HashMap<String, ForwardStatePayload>>,
    /// Shared engine channel drained by the bridge; cloned for `MetricsScheduler`/`ShellRegistry`.
    engine_tx: mpsc::Sender<EngineEvent>,
}

impl AppRuntime {
    pub fn new(engine_tx: mpsc::Sender<EngineEvent>, pty: ShellRegistry) -> Self {
        Self {
            hosts: RwLock::new(Vec::new()),
            poll: Mutex::new(None),
            pty: Mutex::new(pty),
            term_channels: Mutex::new(HashMap::new()),
            sftp: Mutex::new(HashMap::new()),
            transfer_owner: Mutex::new(HashMap::new()),
            next_transfer_id: AtomicU64::new(0),
            update_check_started: AtomicBool::new(false),
            key_setup: Mutex::new(None),
            sessions: Mutex::new(IdLedger::default()),
            tunnels: Mutex::new(ForwardSupervisor::new(engine_tx.clone())),
            tunnels_autostarted: AtomicBool::new(false),
            tunnel_statuses: Mutex::new(HashMap::new()),
            engine_tx,
        }
    }

    /// Swap the host cache for a newly loaded list.
    pub fn replace_inventory(&self, hosts: Vec<HostEntry>) {
        *self.hosts.write().expect("hosts lock poisoned") = hosts;
    }

    /// Return a clone of the shared engine sender for commands that drive the core directly and
    /// reports through `EngineEvent` on the bridge — key setup and the startup update
    /// check. It is the same channel used by the pollers and PTY sessions.
    pub fn bus(&self) -> mpsc::Sender<EngineEvent> {
        self.engine_tx.clone()
    }

    /// Take a snapshot of the cached hosts as wire payloads (the mapping drops secret fields).
    pub fn host_payloads(&self) -> Vec<HostPayload> {
        self.hosts
            .read()
            .expect("hosts lock poisoned")
            .iter()
            .map(HostPayload::from)
            .collect()
    }

    /// Turn `names` into their complete `HostEntry` records for an op that stays in the backend
    /// (snippet execute, key setup). Secret material is carried along here and never goes over the
    /// IPC boundary. Unknown names are skipped; the order follows `names`.
    pub fn entries_named(&self, names: &[String]) -> Vec<HostEntry> {
        let hosts = self.hosts.read().expect("hosts lock poisoned");
        names
            .iter()
            .filter_map(|name| hosts.iter().find(|h| &h.name == name).cloned())
            .collect()
    }

    /// Clone a single host record for a connect that stays in the backend (SFTP `open` requires the
    /// full `HostEntry`, secrets included; they remain on the backend side,).
    pub fn entry_named(&self, name: &str) -> Option<HostEntry> {
        self.hosts
            .read()
            .expect("hosts lock poisoned")
            .iter()
            .find(|h| h.name == name)
            .cloned()
    }

    /// Fire a metric poll of every host right away. Does nothing if
    /// the pollers have not started yet. Non-blocking — it merely nudges the poller tasks.
    pub fn resample_all(&self) {
        if let Some(poll) = self.poll.lock().expect("poll lock poisoned").as_ref() {
            poll.nudge_all();
        }
    }

    /// Claim the only key-setup slot for `host`. `Ok` begins the run; `Err` gives the name of the
    /// host that already has one running, so a concurrent start is refused rather than racing
    /// another `hosts.toml` write and clobbering the progress panel. Works together with
    /// `end_provision`, which is called on every terminal outcome of the run.
    pub fn try_begin_provision(&self, host: &str) -> Result<(), String> {
        let mut slot = self.key_setup.lock().expect("key_setup lock poisoned");
        if let Some(active) = slot.as_ref() {
            return Err(format!("Key setup is already running for '{active}'"));
        }
        *slot = Some(host.to_string());
        Ok(())
    }

    /// Free the key-setup slot once a run arrives at any terminal outcome.
    pub fn end_provision(&self) {
        *self.key_setup.lock().expect("key_setup lock poisoned") = None;
    }

    /// Claim the one-shot startup update check: `true` exactly once, at the first call.
    /// Triggered from `rescan_inventory` so the check runs only once the frontend's event
    /// bridge is listening, and `update-available` is never lost to a listener race.
    pub fn claim_release_probe(&self) -> bool {
        self.update_check_started
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_ok()
    }

    /// Launch (or relaunch) the pollers for the cached hosts. It has to run within the
    /// Tauri async runtime, since `MetricsScheduler::start` spawns tokio tasks.
    pub fn restart_schedulers(&self) {
        let hosts = self.hosts.read().expect("hosts lock poisoned").clone();
        let mut poll = self.poll.lock().expect("poll lock poisoned");
        if let Some(old) = poll.take() {
            old.halt();
        }
        *poll = Some(MetricsScheduler::launch(
            hosts,
            self.engine_tx.clone(),
            SAMPLE_PERIOD,
        ));
    }

    /// Launch (or relaunch) the tunnel of `name`. It has to run within the Tauri async runtime —
    /// because the tunnel runs as a tokio task.
    pub fn start_forward(&self, name: &str) -> Result<(), String> {
        let host = self
            .entry_named(name)
            .ok_or_else(|| format!("unknown host '{name}'"))?;
        if host.local_forwards.is_empty() {
            return Err(format!("'{name}' has no port forwards"));
        }
        self.tunnels
            .lock()
            .expect("tunnels lock poisoned")
            .launch(host);
        Ok(())
    }

    /// Halt the tunnel of `name`; does nothing when none is running.
    pub fn stop_forward(&self, name: &str) {
        self.tunnels
            .lock()
            .expect("tunnels lock poisoned")
            .halt(name);
    }

    /// Bring the running tunnels in line with a reloaded host list: relaunch those whose
    /// connection or rules changed, and stop those whose host or rules disappeared.
    pub fn sync_forwards(&self) {
        let hosts = self.hosts.read().expect("hosts lock poisoned").clone();
        self.tunnels
            .lock()
            .expect("tunnels lock poisoned")
            .reconcile(&hosts);
    }

    /// Launch each tunnel flagged to start on launch — once only, on the first call that
    /// finds hosts loaded. It is triggered from `rescan_inventory`, so the statuses reach
    /// a frontend that is already listening.
    pub fn autostart_forwards(&self) {
        if self
            .tunnels_autostarted
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_err()
        {
            return;
        }
        let hosts = self.hosts.read().expect("hosts lock poisoned").clone();
        self.tunnels
            .lock()
            .expect("tunnels lock poisoned")
            .launch_flagged(&hosts);
    }

    /// Store a tunnel's status and `dispatch` it under a single lock, which keeps a replay from
    /// ever delivering an older status after a newer one.
    pub fn forward_state_changed(
        &self,
        host_name: &str,
        status: &ForwardStatePayload,
        emit: impl FnOnce(),
    ) {
        let mut statuses = self
            .tunnel_statuses
            .lock()
            .expect("tunnel_statuses lock poisoned");
        if matches!(status, ForwardStatePayload::Stopped) {
            statuses.remove(host_name);
        } else {
            statuses.insert(host_name.to_string(), status.clone());
        }
        emit();
    }

    /// `dispatch` the latest status of every tunnel belonging to a host still in the list — the
    /// frontend's store is empty after a reload. A status left behind by a host
    /// that no longer exists is dropped here.
    pub fn replay_forward_states(&self, mut emit: impl FnMut(&str, &ForwardStatePayload)) {
        let names: Vec<String> = self
            .hosts
            .read()
            .expect("hosts lock poisoned")
            .iter()
            .map(|h| h.name.clone())
            .collect();
        let mut statuses = self
            .tunnel_statuses
            .lock()
            .expect("tunnel_statuses lock poisoned");
        statuses.retain(|name, _| names.contains(name));
        for (name, status) in statuses.iter() {
            emit(name, status);
        }
    }

    /// Open a terminal for `host_name`, connecting its raw-output `channel`, and return
    /// the public session id. The session task starts here yet cannot emit output
    /// until it connects, so registering the channel immediately after `open` beats the
    /// first byte. Locks are acquired without nesting to avoid deadlocks.
    pub fn attach_shell(
        &self,
        host_name: &str,
        cols: u16,
        rows: u16,
        channel: Channel<ShellChunk>,
    ) -> Result<SessionId, String> {
        let host = self
            .hosts
            .read()
            .expect("hosts lock poisoned")
            .iter()
            .find(|h| h.name == host_name)
            .cloned()
            .ok_or_else(|| format!("unknown host '{host_name}'"))?;
        let inner = self
            .pty
            .lock()
            .expect("pty lock poisoned")
            .spawn(&host, cols, rows, self.engine_tx.clone())
            .map_err(|e| e.to_string())?;
        self.term_channels
            .lock()
            .expect("term_channels lock poisoned")
            .insert(inner, channel);
        Ok(self
            .sessions
            .lock()
            .expect("sessions lock poisoned")
            .bind_shell(inner))
    }

    /// Look up the live PTY inner id of a public id and run `f` on the manager. The
    /// non-nested lock order (sessions released before pty is taken) is kept in this place only,
    /// so write/resize cannot diverge. Unknown/closed ids do nothing.
    fn on_shell_spawned(&self, public: SessionId, f: impl FnOnce(&mut ShellRegistry, SessionId)) {
        let inner = self
            .sessions
            .lock()
            .expect("sessions lock poisoned")
            .inner_of(public);
        if let Some(inner) = inner {
            let mut pty = self.pty.lock().expect("pty lock poisoned");
            f(&mut pty, inner);
        }
    }

    /// Pass keystrokes on to a terminal. Unknown/closed ids do nothing.
    pub fn shell_input(&self, public: SessionId, data: &[u8]) {
        self.on_shell_spawned(public, |pty, inner| {
            let _ = pty.send_input(inner, data);
        });
    }

    /// Pass a resize (window_change) on to a terminal. Unknown/closed ids do nothing.
    pub fn shell_resize_to(&self, public: SessionId, cols: u16, rows: u16) {
        self.on_shell_spawned(public, |pty, inner| {
            let _ = pty.set_size(inner, cols, rows);
        });
    }

    /// Close requested by the user: shut down the core session and discard its routing state,
    /// so the later `ShellClosed` of the task finds no mapping and emits no `terminal-exited`
    /// (the frontend has already torn the tab down,).
    pub fn shell_detach(&self, public: SessionId) {
        let inner = self
            .sessions
            .lock()
            .expect("sessions lock poisoned")
            .release_public(public);
        if let Some(inner) = inner {
            self.pty.lock().expect("pty lock poisoned").terminate(inner);
            self.term_channels
                .lock()
                .expect("term_channels lock poisoned")
                .remove(&inner);
        }
    }

    /// Send a raw PTY chunk (identified by inner id) to the channel of its tab. Called by
    /// the raw-output forwarder; unknown/closed ids are discarded. Gives `true` if a
    /// tab accepted it.
    pub fn push_shell_output(&self, inner: SessionId, bytes: Vec<u8>) -> bool {
        let channel = self
            .term_channels
            .lock()
            .expect("term_channels lock poisoned")
            .get(&inner)
            .cloned();
        channel.is_some_and(|channel| channel.send(ShellChunk(bytes)).is_ok())
    }

    /// Exit from the remote side: translate the inner id into its public id and discard all
    /// routing state. Yields the public id for which to emit `terminal-exited`, or `None` if
    /// the user had already closed it. The finished task never prunes its own
    /// `ShellRegistry` slot, hence we `terminate` it
    /// here (a control send to a dead task that does nothing) so the session Vec
    /// entry does not leak on every remote exit or failed connect.
    pub fn shell_ended(&self, inner: SessionId) -> Option<SessionId> {
        let public = self
            .sessions
            .lock()
            .expect("sessions lock poisoned")
            .release_inner(inner);
        self.pty.lock().expect("pty lock poisoned").terminate(inner);
        self.term_channels
            .lock()
            .expect("term_channels lock poisoned")
            .remove(&inner);
        public
    }

    /// Keep a newly connected SFTP manager under a new public session id.
    /// The id is taken from the shared registry, so it can never clash with a terminal id.
    pub fn register_files(&self, manager: FilesWorker) -> SessionId {
        let id = self
            .sessions
            .lock()
            .expect("sessions lock poisoned")
            .mint_id();
        self.sftp
            .lock()
            .expect("sftp lock poisoned")
            .insert(id, manager);
        id
    }

    /// Queue a command for a live SFTP session. Unknown/closed ids do nothing
    /// (fire-and-forget, matching the core's own model,).
    pub fn dispatch_files(&self, session_id: SessionId, cmd: FilesOrder) {
        if let Some(manager) = self
            .sftp
            .lock()
            .expect("sftp lock poisoned")
            .get(&session_id)
        {
            manager.enqueue(cmd);
        }
    }

    /// Abort the transfer that a live SFTP session is running; unknown ids do nothing.
    pub fn abort_files(&self, session_id: SessionId) {
        if let Some(manager) = self
            .sftp
            .lock()
            .expect("sftp lock poisoned")
            .get(&session_id)
        {
            manager.abort();
        }
    }

    /// Hand out a transfer id owned by `session_id`, so that its `TransferAdvanced`
    /// events get routed back to the correct tab through `transfer_owner`.
    pub fn next_transfer_id(&self, session_id: SessionId) -> TransferKey {
        let id = self.next_transfer_id.fetch_add(1, Ordering::Relaxed) + 1;
        self.transfer_owner
            .lock()
            .expect("transfer_owner lock poisoned")
            .insert(id, session_id);
        id
    }

    /// Session owning a transfer id, used to route progress.
    pub fn transfer_owner(&self, transfer_id: TransferKey) -> Option<SessionId> {
        self.transfer_owner
            .lock()
            .expect("transfer_owner lock poisoned")
            .get(&transfer_id)
            .copied()
    }

    /// SFTP close requested by the user: drop the manager (its transfer is cancelled and its task
    /// gets a graceful `Disconnect`) and prune the transfer-owner entries of this session.
    pub fn drop_files(&self, session_id: SessionId) {
        if let Some(manager) = self
            .sftp
            .lock()
            .expect("sftp lock poisoned")
            .remove(&session_id)
        {
            manager.detach();
        }
        self.transfer_owner
            .lock()
            .expect("transfer_owner lock poisoned")
            .retain(|_, owner| *owner != session_id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn verifies_public_ids_are_unique_and_monotonic() {
        let mut reg = IdLedger::default();
        let a = reg.bind_shell(1);
        let b = reg.bind_shell(2);
        let c = reg.bind_shell(3);
        assert_eq!((a, b, c), (1, 2, 3));
    }

    #[test]
    fn verifies_distinct_inner_ids_get_distinct_public_ids() {
        // Even if two PTY sessions (hypothetically) shared an inner id space, they still map
        // to distinct public ids — the frontend never observes a collision.
        let mut reg = IdLedger::default();
        let first = reg.bind_shell(1);
        let second = reg.bind_shell(1);
        assert_ne!(first, second);
    }

    #[test]
    fn verifies_maps_public_to_inner_both_ways() {
        let mut reg = IdLedger::default();
        let public = reg.bind_shell(7);
        assert_eq!(reg.inner_of(public), Some(7));
    }

    #[test]
    fn verifies_remove_by_public_clears_both_directions() {
        let mut reg = IdLedger::default();
        let public = reg.bind_shell(7);
        assert_eq!(reg.release_public(public), Some(7));
        assert_eq!(reg.inner_of(public), None);
        // The reverse mapping has disappeared as well: a late exit has nothing to emit.
        assert_eq!(reg.release_inner(7), None);
    }

    #[test]
    fn verifies_remove_by_pty_returns_public_for_the_exit_event() {
        let mut reg = IdLedger::default();
        let public = reg.bind_shell(9);
        assert_eq!(reg.release_inner(9), Some(public));
        assert_eq!(reg.inner_of(public), None);
    }

    #[test]
    fn verifies_removing_one_session_leaves_others_intact() {
        let mut reg = IdLedger::default();
        let a = reg.bind_shell(10);
        let b = reg.bind_shell(20);
        reg.release_public(a);
        assert_eq!(reg.inner_of(b), Some(20));
    }

    #[test]
    fn verifies_unknown_ids_resolve_to_none() {
        let reg = IdLedger::default();
        assert_eq!(reg.inner_of(999), None);
    }

    #[test]
    fn verifies_sftp_and_terminal_ids_share_one_monotonic_space() {
        // An SFTP `mint_id` and a terminal `register` take from one shared counter, so
        // the frontend never sees a terminal id clash with an SFTP id.
        let mut reg = IdLedger::default();
        let term = reg.bind_shell(1);
        let sftp = reg.mint_id();
        let term2 = reg.bind_shell(1);
        assert_eq!((term, sftp, term2), (1, 2, 3));
        // The SFTP id lacks an inner PTY mapping — it is indexed directly by its public id.
        assert_eq!(reg.inner_of(sftp), None);
    }

    #[test]
    fn verifies_transfer_ids_are_unique_and_route_to_their_owning_session() {
        let (engine_tx, _engine_rx) = mpsc::channel::<EngineEvent>(8);
        let state = AppRuntime::new(engine_tx, ShellRegistry::new());

        // Each of two concurrent SFTP tabs (public ids 1 and 2) starts transfers.
        let (a, b) = (1, 2);
        let t1 = state.next_transfer_id(a);
        let t2 = state.next_transfer_id(b);
        let t3 = state.next_transfer_id(a);
        assert!(
            t1 != t2 && t2 != t3 && t1 != t3,
            "transfer ids must be unique"
        );
        assert_eq!(state.transfer_owner(t1), Some(a));
        assert_eq!(state.transfer_owner(t2), Some(b));
        assert_eq!(state.transfer_owner(t3), Some(a));
        assert_eq!(state.transfer_owner(999), None);

        // Closing a session prunes just its own transfers; the other tab stays unaffected.
        state.drop_files(a);
        assert_eq!(state.transfer_owner(t1), None);
        assert_eq!(state.transfer_owner(t3), None);
        assert_eq!(state.transfer_owner(t2), Some(b));
    }

    // A remote exit has to prune the core PtyManager slot (the finished task never removes
    // its own entry). If `pty.close` is missing in `shell_ended`, each exit leaks.
    #[tokio::test]
    async fn verifies_remote_exit_prunes_the_pty_session() {
        let (engine_tx, _engine_rx) = mpsc::channel::<EngineEvent>(8);
        let (raw_tx, _raw_rx) = mpsc::channel(8);
        let state = AppRuntime::new(engine_tx, ShellRegistry::with_byte_tap(raw_tx));
        state.replace_inventory(vec![HostEntry {
            name: "h".to_string(),
            ..HostEntry::default()
        }]);

        // A do-nothing output channel suffices — the test checks lifecycle, not bytes.
        let channel = Channel::new(|_| Ok(()));
        let public = state.attach_shell("h", 80, 24, channel).unwrap();
        let inner = state
            .sessions
            .lock()
            .unwrap()
            .inner_of(public)
            .expect("registered");

        // Live session: `screen_for` returns Some only as long as the manager holds the slot.
        assert!(state.pty.lock().unwrap().screen_for(inner).is_some());

        assert_eq!(state.shell_ended(inner), Some(public));
        // Pruned — no PtyManager.sessions entry is left leaking.
        assert!(state.pty.lock().unwrap().screen_for(inner).is_none());
    }

    #[test]
    fn verifies_key_setup_runs_one_at_a_time() {
        // A second start while another is in flight gets rejected (no racing hosts.toml write /
        // panel clobber); the slot is freed on the terminal outcome, so a retry succeeds.
        let (engine_tx, _engine_rx) = mpsc::channel::<EngineEvent>(8);
        let state = AppRuntime::new(engine_tx, ShellRegistry::new());

        assert!(state.try_begin_provision("web-1").is_ok());
        let busy = state.try_begin_provision("web-2").unwrap_err();
        assert!(
            busy.contains("web-1"),
            "rejection names the busy host: {busy}"
        );
        // Nor can the same host be started twice.
        assert!(state.try_begin_provision("web-1").is_err());

        state.end_provision();
        assert!(state.try_begin_provision("web-2").is_ok());
    }

    #[test]
    fn verifies_update_check_is_claimed_exactly_once() {
        // The startup update check has to run once (on the first reload) and never again — so a
        // later `rescan_inventory` (after a host edit) does not hit GitHub again.
        let (engine_tx, _engine_rx) = mpsc::channel::<EngineEvent>(8);
        let state = AppRuntime::new(engine_tx, ShellRegistry::new());
        assert!(state.claim_release_probe());
        assert!(!state.claim_release_probe());
        assert!(!state.claim_release_probe());
    }

    #[test]
    fn verifies_open_terminal_rejects_an_unknown_host() {
        let (engine_tx, _engine_rx) = mpsc::channel::<EngineEvent>(8);
        let state = AppRuntime::new(engine_tx, ShellRegistry::new());
        let channel = Channel::new(|_| Ok(()));
        assert!(state.attach_shell("nope", 80, 24, channel).is_err());
    }

    fn forwarding_host(name: &str, autostart: bool, forwards: &[&str]) -> HostEntry {
        HostEntry {
            name: name.to_string(),
            // No one answers on port 1, so a tunnel that is started simply keeps retrying.
            hostname: "127.0.0.1".to_string(),
            port: 1,
            local_forwards: forwards.iter().map(|f| f.parse().expect("rule")).collect(),
            tunnel_autostart: autostart,
            ..HostEntry::default()
        }
    }

    /// A loopback port on which nothing is listening at this moment.
    fn free_port() -> u16 {
        let probe = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
        probe.local_addr().expect("addr").port()
    }

    #[tokio::test]
    async fn verifies_start_tunnel_needs_a_known_host_with_forwards() {
        let (engine_tx, _engine_rx) = mpsc::channel::<EngineEvent>(8);
        let state = AppRuntime::new(engine_tx, ShellRegistry::new());
        state.replace_inventory(vec![forwarding_host("bare", false, &[])]);
        assert!(
            state
                .start_forward("ghost")
                .unwrap_err()
                .contains("unknown host")
        );
        assert!(
            state
                .start_forward("bare")
                .unwrap_err()
                .contains("no port forwards")
        );
    }

    #[tokio::test]
    async fn verifies_tunnels_autostart_once_and_only_where_asked() {
        let (engine_tx, _engine_rx) = mpsc::channel::<EngineEvent>(64);
        let state = AppRuntime::new(engine_tx, ShellRegistry::new());
        let rule = |port: u16| format!("{port}:localhost:80");
        state.replace_inventory(vec![
            forwarding_host("auto", true, &[&rule(free_port())]),
            forwarding_host("manual", false, &[&rule(free_port())]),
            forwarding_host("empty", true, &[]),
        ]);

        state.autostart_forwards();
        let running = |name| state.tunnels.lock().unwrap().is_active(name);
        assert!(running("auto"));
        assert!(!running("manual") && !running("empty"));

        // A subsequent reload must not start what the user has stopped since.
        state.stop_forward("auto");
        state.autostart_forwards();
        assert!(!running("auto"));
    }

    #[test]
    fn case_reloaded_frontend_gets_the_live_tunnel_statuses_back() {
        let (engine_tx, _engine_rx) = mpsc::channel::<EngineEvent>(8);
        let state = AppRuntime::new(engine_tx, ShellRegistry::new());
        state.replace_inventory(vec![
            forwarding_host("up", false, &[]),
            forwarding_host("down", false, &[]),
        ]);

        let mut emitted = 0;
        let retrying = ForwardStatePayload::Retrying {
            message: "connection lost".to_string(),
        };
        state.forward_state_changed("up", &ForwardStatePayload::Up, || emitted += 1);
        state.forward_state_changed("down", &retrying, || emitted += 1);
        state.forward_state_changed("down", &ForwardStatePayload::Stopped, || emitted += 1);
        state.forward_state_changed("gone", &ForwardStatePayload::Up, || emitted += 1);
        assert_eq!(emitted, 4, "every change still goes out live");

        // Only a tunnel that has not stopped, belonging to a host still listed, returns.
        let mut replayed = Vec::new();
        state.replay_forward_states(|name, status| {
            replayed.push((name.to_string(), status.clone()))
        });
        assert_eq!(replayed.len(), 1);
        assert_eq!(replayed[0].0, "up");
        assert!(matches!(replayed[0].1, ForwardStatePayload::Up));
    }
}
