//! Forwarding of local ports — the `ssh -L` / `PortForward` model.
//!
//! The tunnel of a host is a single SSH connection that carries all the
//! [`PortForward`] entries the host defines. Each forward listens on a local
//! port, and each connection it accepts travels over a `direct-tcpip` channel of
//! its own to `remote_host:remote_port`, which the server resolves — hence
//! `localhost` there means the server's own loopback.
//!
//! One task per host is run by [`ForwardSupervisor`]. The local ports get bound
//! ahead of the first dial and stay held until the tunnel stops, so a dropped
//! connection never passes them to another process: the task reconnects using a
//! backoff, while connections arriving in the meantime sit in the listen backlog.
//! Each change is reported as [`EngineEvent::TunnelStatusChanged`].

use std::collections::HashMap;
use std::fmt;
use std::future::poll_fn;
use std::io;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::str::FromStr;
use std::sync::Arc;
use std::task::Poll;
use std::time::{Duration, Instant};

use serde::Serialize;
use tokio::io::AsyncWriteExt;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{mpsc, oneshot};
use tokio::task::{JoinHandle, JoinSet};
use tokio::time;

use crate::notices::EngineEvent;
use crate::ssh::entry::HostEntry;
use crate::ssh::keyring;
use crate::ssh::remote::{
    LinkChain, PasswordPlan, dial_and_login, dial_budget, needs_passphrase, pending_login,
    was_declined,
};
use crate::ssh::secrets;

// ---------------------------------------------------------------------------
// LocalForward
// ---------------------------------------------------------------------------

/// A single `ssh -L` rule: `[bind_address:]port:host:hostport`.
///
/// It is saved in `hosts.toml` using that same notation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(into = "String")]
pub struct PortForward {
    /// Local address where it listens. `None` and `localhost` stand for the
    /// loopback alone, as in ssh; `*` or an empty address stand for all interfaces.
    pub bind_address: Option<String>,
    /// Local port where it listens.
    pub bind_port: u16,
    /// The destination the server connects to, resolved on the server's side.
    pub remote_host: String,
    /// Port on the destination that the server connects to.
    pub remote_port: u16,
}

impl FromStr for PortForward {
    type Err = String;

    fn from_str(spec: &str) -> Result<Self, Self::Err> {
        let spec = spec.trim();
        let usage = || format!("expected [bind_address:]port:host:hostport, got '{spec}'");
        let fields = split_forward_fields(spec).ok_or_else(usage)?;
        let (bind_address, bind_port, remote_host, remote_port) = match fields.as_slice() {
            [port, host, hostport] => (None, *port, *host, *hostport),
            [bind, port, host, hostport] => (Some(*bind), *port, *host, *hostport),
            _ => return Err(usage()),
        };
        if remote_host.is_empty() {
            return Err(usage());
        }
        Ok(Self {
            bind_address: bind_address.map(str::to_string),
            bind_port: parse_forward_port(bind_port, spec)?,
            remote_host: remote_host.to_string(),
            remote_port: parse_forward_port(remote_port, spec)?,
        })
    }
}

impl fmt::Display for PortForward {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(bind) = &self.bind_address {
            write!(f, "{}:", unbracket(bind))?;
        }
        write!(
            f,
            "{}:{}:{}",
            self.bind_port,
            unbracket(&self.remote_host),
            self.remote_port
        )
    }
}

impl From<PortForward> for String {
    fn from(forward: PortForward) -> Self {
        forward.to_string()
    }
}

/// Splits at the colons found outside `[...]`, removing the brackets around an
/// IPv6 address. Gives `None` if a bracket is left unclosed.
fn split_forward_fields(spec: &str) -> Option<Vec<&str>> {
    let mut fields = Vec::new();
    let mut start = 0;
    let mut in_brackets = false;
    for (i, c) in spec.char_indices() {
        match c {
            '[' => in_brackets = true,
            ']' => in_brackets = false,
            ':' if !in_brackets => {
                fields.push(&spec[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    if in_brackets {
        return None;
    }
    fields.push(&spec[start..]);
    Some(
        fields
            .into_iter()
            .map(|f| {
                f.strip_prefix('[')
                    .and_then(|f| f.strip_suffix(']'))
                    .unwrap_or(f)
            })
            .collect(),
    )
}

fn parse_forward_port(value: &str, spec: &str) -> Result<u16, String> {
    value
        .parse::<u16>()
        .ok()
        .filter(|&p| p != 0)
        .ok_or_else(|| format!("'{value}' is not a port between 1 and 65535 in '{spec}'"))
}

/// Brackets are required for an IPv6 address to withstand the colon-separated notation.
fn unbracket(address: &str) -> String {
    if address.contains(':') {
        format!("[{address}]")
    } else {
        address.to_string()
    }
}

// ---------------------------------------------------------------------------
// TunnelStatus
// ---------------------------------------------------------------------------

/// The current situation of a host's tunnel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ForwardState {
    /// Dialling the host: either the first attempt or the following one after a drop.
    Connecting,
    /// Connected, and all forwards are listening.
    Up,
    /// The connection failed or was dropped; a backoff precedes another attempt.
    /// Meanwhile the ports remain bound.
    Retrying(String),
    /// Finished with no further retries: a port failed to bind, or the server
    /// rejected the credentials or its host key.
    Failed(String),
    /// Halted because it was asked to.
    Stopped,
}

// ---------------------------------------------------------------------------
// TunnelManager
// ---------------------------------------------------------------------------

/// Wait before the next dial once a connection has failed or dropped. The final
/// step is repeated.
const REDIAL_DELAYS: [Duration; 5] = [
    Duration::from_secs(1),
    Duration::from_secs(2),
    Duration::from_secs(5),
    Duration::from_secs(10),
    Duration::from_secs(30),
];

/// A connection that stays up this long resets the backoff. Resetting merely on
/// connect would redial every second a server that accepts us and then drops us.
const SETTLED_AFTER: Duration = Duration::from_secs(60);

/// Extra margin beyond [`dial_budget`] for the password steps of a login.
const LOGIN_BUDGET: Duration = Duration::from_secs(20);

/// Retry interval for a tunnel that has neither a key that gets in nor a password.
const SILENT_REDIAL: Duration = Duration::from_secs(60);

/// Interval at which a live tunnel verifies its connection is still alive. The
/// keepalives spot a dead peer first; this merely catches whatever they missed.
const PULSE_EVERY: Duration = Duration::from_secs(1);

/// Executes the tunnels of all hosts, a task for each.
///
/// All of them stop when the manager is dropped.
#[derive(Debug)]
pub struct ForwardSupervisor {
    tx: mpsc::Sender<EngineEvent>,
    runs: HashMap<String, ForwardJob>,
}

/// The tunnel task of one host. A stopped run remains listed until it has finished
/// winding down, so a start immediately afterwards still waits for the ports it holds.
#[derive(Debug)]
struct ForwardJob {
    /// The host as it was when the tunnel started, so a later edit can be told apart.
    host: HostEntry,
    /// Ends the task when dropped or fired; `None` after the task has been asked to end.
    cancel: Option<oneshot::Sender<()>>,
    task: JoinHandle<()>,
}

impl ForwardJob {
    /// Requests that the task end; on the way out it reports [`ForwardState::Stopped`].
    fn stop(&mut self) {
        if let Some(stop) = self.cancel.take() {
            let _ = stop.send(());
        }
    }
}

impl ForwardSupervisor {
    /// Builds a manager that sends its reports through `tx`.
    pub fn new(tx: mpsc::Sender<EngineEvent>) -> Self {
        Self {
            tx,
            runs: HashMap::new(),
        }
    }

    /// Starts the tunnel of `host`, or restarts it if one is running already. The
    /// new run waits until the old one frees the ports before it binds them.
    ///
    /// It has to be called inside a tokio runtime.
    pub fn launch(&mut self, host: HostEntry) {
        let previous = self.runs.remove(&host.name).map(|mut run| {
            run.stop();
            run.task
        });
        let (stop, stop_rx) = oneshot::channel();
        let task = tokio::spawn(drive_forward(
            host.clone(),
            self.tx.clone(),
            stop_rx,
            previous,
        ));
        let stop = Some(stop);
        self.runs.insert(
            host.name.clone(),
            ForwardJob {
                host,
                cancel: stop,
                task,
            },
        );
    }

    /// Starts the tunnel of each host that is flagged to start on launch.
    pub fn launch_flagged(&mut self, hosts: &[HostEntry]) {
        for host in hosts {
            if host.tunnel_autostart && !host.local_forwards.is_empty() {
                self.launch(host.clone());
            }
        }
    }

    /// Stops the tunnel of `name`. It does nothing if there isn't one.
    pub fn halt(&mut self, name: &str) {
        if let Some(run) = self.runs.get_mut(name) {
            run.stop();
        }
    }

    /// Tells whether `name` has a tunnel that is neither finished nor stopped.
    pub fn is_active(&self, name: &str) -> bool {
        self.runs
            .get(name)
            .is_some_and(|run| run.cancel.is_some() && !run.task.is_finished())
    }

    /// Aligns the running tunnels with an edited host list: a host that has
    /// disappeared, or has no forwards remaining, gets stopped, while one whose
    /// connection or forwards changed gets restarted. Nothing that wasn't running is started.
    pub fn reconcile(&mut self, hosts: &[HostEntry]) {
        self.runs.retain(|_, run| !run.task.is_finished());
        let names: Vec<String> = self.runs.keys().cloned().collect();
        for name in names {
            if !self.is_active(&name) {
                continue;
            }
            match hosts.iter().find(|h| h.name == name) {
                Some(host) if host.local_forwards.is_empty() => self.halt(&name),
                Some(host)
                    if self
                        .runs
                        .get(&name)
                        .is_some_and(|r| forwards_differ(&r.host, host)) =>
                {
                    self.launch(host.clone());
                }
                Some(_) => {}
                None => self.halt(&name),
            }
        }
    }

    /// Stops all the tunnels.
    pub fn halt_all(mut self) {
        for run in self.runs.values_mut() {
            run.stop();
        }
    }
}

/// Tells whether an edit changed anything that a running tunnel was started with.
fn forwards_differ(before: &HostEntry, after: &HostEntry) -> bool {
    before.hostname != after.hostname
        || before.port != after.port
        || before.user != after.user
        || before.identity_file != after.identity_file
        || before.identities_only != after.identities_only
        || before.password != after.password
        || before.proxy_jump != after.proxy_jump
        || before.local_forwards != after.local_forwards
}

// ---------------------------------------------------------------------------
// Tunnel task
// ---------------------------------------------------------------------------

async fn drive_forward(
    host: HostEntry,
    tx: mpsc::Sender<EngineEvent>,
    mut stop: oneshot::Receiver<()>,
    previous: Option<JoinHandle<()>>,
) {
    // A restart must not compete with its predecessor for the ports — even if it
    // gets stopped first, or the following run would inherit that race. The
    // predecessor was already told to stop, so the wait is brief.
    if let Some(previous) = previous {
        let _ = previous.await;
    }
    let status = tokio::select! {
        biased;
        _ = &mut stop => ForwardState::Stopped,
        status = run_listeners(&host, &tx) => status,
    };
    // By this point `run_listeners` has been dropped, so the ports are free once more.
    publish_state(&tx, &host.name, status).await;
}

/// Keeps the ports held and the connection alive. It returns only when the tunnel
/// is unable to continue.
async fn run_listeners(host: &HostEntry, tx: &mpsc::Sender<EngineEvent>) -> ForwardState {
    if host.local_forwards.is_empty() {
        return ForwardState::Failed(String::from("no port forwards are set up for this host"));
    }
    let listeners = match listen_all(&host.local_forwards).await {
        Ok(listeners) => listeners,
        Err(e) => return ForwardState::Failed(e),
    };

    // Connecting is reported by the first dial alone; a retry goes on showing the
    // reason the previous attempt failed until one succeeds.
    publish_state(tx, &host.name, ForwardState::Connecting).await;
    let mut retry = 0;
    loop {
        let budget = dial_budget(host).await + LOGIN_BUDGET;
        let mut locked = None;
        let mut waiting = None;
        let reason =
            match time::timeout(budget, dial_and_login(host, PasswordPlan::Remembered)).await {
                Ok(Ok(conn)) => {
                    publish_state(tx, &host.name, ForwardState::Up).await;
                    let since = Instant::now();
                    let reason = forward_conn(Arc::new(conn), &listeners, tx, &host.name).await;
                    if since.elapsed() >= SETTLED_AFTER {
                        retry = 0;
                    }
                    reason
                }
                Ok(Err(e)) if was_declined(&e) => return ForwardState::Failed(format!("{e:#}")),
                Ok(Err(e)) => {
                    locked = needs_passphrase(&e).map(str::to_owned);
                    waiting = pending_login(&e).map(str::to_owned);
                    format!("{e:#}")
                }
                Err(_) => format!(
                    "no answer from {} within {}s",
                    host.hostname,
                    budget.as_secs()
                ),
            };
        tracing::debug!(host = %host.name, %reason, "tunnel down");
        publish_state(tx, &host.name, ForwardState::Retrying(reason)).await;
        if let Some(login) = waiting {
            // Redialling is useless until the key gets unlocked or a password is
            // typed for the login (in a terminal, for instance), and each try counts
            // as a failed login on the server: keep the ports and wait for either.
            if let Some(path) = locked {
                keyring::request_passphrase_once(tx, &host.name, &path).await;
                tokio::select! {
                    () = keyring::await_unlock(&path) => {}
                    () = secrets::stashed(&login) => {}
                }
            } else {
                // No key got in, something an agent unlocked in the meantime could
                // change: check again every so often.
                tokio::select! {
                    () = secrets::stashed(&login) => {}
                    () = time::sleep(SILENT_REDIAL) => {}
                }
            }
            continue;
        }
        time::sleep(REDIAL_DELAYS[retry]).await;
        retry = (retry + 1).min(REDIAL_DELAYS.len() - 1);
    }
}

/// A forward that is bound: its rule, plus all the sockets it listens on.
type ListenerBound = (PortForward, Vec<TcpListener>);

/// Binds all the forwards or none of them: a tunnel lacking one of its ports would
/// appear up while silently not serving it.
async fn listen_all(forwards: &[PortForward]) -> Result<Vec<ListenerBound>, String> {
    let mut bound = Vec::with_capacity(forwards.len());
    for forward in forwards {
        bound.push((forward.clone(), bind_one(forward).await?));
    }
    Ok(bound)
}

/// Binds the addresses of a single forward. The loopback covers IPv4 and, if the
/// system has it, IPv6 — like ssh — so `localhost` gets to the tunnel no matter
/// which family a client tries first.
async fn bind_one(forward: &PortForward) -> Result<Vec<TcpListener>, String> {
    let port = forward.bind_port;
    let failed = |address: &str, e: io::Error| format!("cannot listen on {address}:{port}: {e}");
    let (required, optional): (Vec<SocketAddr>, Vec<SocketAddr>) =
        match forward.bind_address.as_deref() {
            None | Some("localhost") => (
                vec![SocketAddr::from((Ipv4Addr::LOCALHOST, port))],
                vec![SocketAddr::from((Ipv6Addr::LOCALHOST, port))],
            ),
            Some("" | "*") => (
                vec![SocketAddr::from((Ipv4Addr::UNSPECIFIED, port))],
                vec![],
            ),
            Some(address) => match address.parse::<IpAddr>() {
                Ok(ip) => (vec![SocketAddr::new(ip, port)], vec![]),
                Err(_) => (
                    tokio::net::lookup_host((address, port))
                        .await
                        .map_err(|e| failed(address, e))?
                        .collect(),
                    vec![],
                ),
            },
        };

    let mut listeners = Vec::new();
    for address in required {
        listeners.push(
            TcpListener::bind(address)
                .await
                .map_err(|e| failed(&address.ip().to_string(), e))?,
        );
    }
    for address in optional {
        match TcpListener::bind(address).await {
            Ok(listener) => listeners.push(listener),
            Err(e) => tracing::debug!(%address, error = %e, "optional forward address skipped"),
        }
    }
    Ok(listeners)
}

/// Serves the forwards through `conn` until the connection closes, then returns the reason.
///
/// Each accepted connection runs in a task of its own; all of them finish along with
/// this call, as their channels die with the connection regardless.
async fn forward_conn(
    conn: Arc<LinkChain>,
    listeners: &[ListenerBound],
    tx: &mpsc::Sender<EngineEvent>,
    name: &str,
) -> String {
    let mut streams = JoinSet::new();
    let mut liveness = time::interval(PULSE_EVERY);
    loop {
        tokio::select! {
            (index, accepted) = accept_loop(listeners) => match accepted {
                Ok((socket, peer)) => {
                    let rule = listeners[index].0.clone();
                    let (tx, name) = (tx.clone(), name.to_string());
                    streams.spawn(relay(Arc::clone(&conn), rule, socket, peer, tx, name));
                }
                // A problem tied to one connection, like a full file table; the listener
                // is fine, so pause briefly rather than spin.
                Err(e) => {
                    tracing::warn!(error = %e, "accepting a forwarded connection failed");
                    time::sleep(Duration::from_millis(100)).await;
                }
            },
            _ = liveness.tick() => {
                if conn.is_closed() {
                    return String::from("connection lost");
                }
            }
            Some(_) = streams.join_next() => {}
        }
    }
}

/// Next connection arriving on the listeners of any forward, paired with that forward's index.
async fn accept_loop(listeners: &[ListenerBound]) -> (usize, io::Result<(TcpStream, SocketAddr)>) {
    poll_fn(|cx| {
        for (index, (_, sockets)) in listeners.iter().enumerate() {
            for socket in sockets {
                if let Poll::Ready(accepted) = socket.poll_accept(cx) {
                    return Poll::Ready((index, accepted));
                }
            }
        }
        Poll::Pending
    })
    .await
}

/// Transports a single accepted connection across a `direct-tcpip` channel of its own.
///
/// Opening waits for as long as the server needs to reach the target, like ssh:
/// abandoning it early would leave behind a channel that the server still opens.
async fn relay(
    conn: Arc<LinkChain>,
    forward: PortForward,
    socket: TcpStream,
    peer: SocketAddr,
    tx: mpsc::Sender<EngineEvent>,
    name: String,
) {
    let opened = conn
        .channel_open_direct_tcpip(
            forward.remote_host.as_str(),
            u32::from(forward.remote_port),
            peer.ip().to_string(),
            u32::from(peer.port()),
        )
        .await;
    let mut channel = match opened {
        Ok(channel) => channel,
        // The tunnel is up, so its status is unchanged; explain why this single
        // connection led nowhere — a stopped service, a server that forbids
        // forwarding — otherwise the user just sees a reset.
        Err(e) => {
            let message = format!("Tunnel to '{name}': {forward} could not be opened: {e}");
            let _ = tx.send(EngineEvent::Fault(message)).await;
            return;
        }
    };
    if let Err(e) = shuttle(socket, &mut channel).await {
        tracing::debug!(%forward, error = %e, "forwarded connection ended");
    }
    // Dropping a channel does not close it: lacking this, each connection that
    // ended abruptly would keep its channel, and the server's socket to the
    // target, open until the tunnel itself went down.
    let _ = channel.close().await;
}

/// Copies in both directions, forwarding EOF, until the remote side has finished.
///
/// An EOF from the local side only half-closes: the reply can still return. It is
/// the remote end that finishes everything, since ssh closes the local socket once
/// the channel closes — the reader can't distinguish a remote EOF from a close, and
/// continuing to write after a close spins in russh until the local peer gives up.
async fn shuttle(
    socket: TcpStream,
    channel: &mut russh::Channel<russh::client::Msg>,
) -> io::Result<()> {
    let (mut local_rx, mut local_tx) = socket.into_split();
    let mut remote_tx = channel.make_writer();
    let mut remote_rx = channel.make_reader();
    let upstream = async {
        tokio::io::copy(&mut local_rx, &mut remote_tx).await?;
        remote_tx.shutdown().await
    };
    let downstream = async {
        tokio::io::copy(&mut remote_rx, &mut local_tx).await?;
        local_tx.shutdown().await
    };
    tokio::pin!(upstream, downstream);
    let mut sending = true;
    loop {
        tokio::select! {
            done = &mut downstream => return done,
            done = &mut upstream, if sending => {
                done?;
                sending = false;
            }
        }
    }
}

async fn publish_state(tx: &mpsc::Sender<EngineEvent>, name: &str, status: ForwardState) {
    let _ = tx
        .send(EngineEvent::ForwardStateChanged(name.to_string(), status))
        .await;
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    fn rule(bind: Option<&str>, port: u16, host: &str, hostport: u16) -> PortForward {
        PortForward {
            bind_address: bind.map(str::to_string),
            bind_port: port,
            remote_host: host.to_string(),
            remote_port: hostport,
        }
    }

    #[test]
    fn case_ssh_notation_parses() {
        let cases = [
            ("9443:127.0.0.1:9443", rule(None, 9443, "127.0.0.1", 9443)),
            (
                "5432:db.internal:5432",
                rule(None, 5432, "db.internal", 5432),
            ),
            (
                "localhost:8080:web:80",
                rule(Some("localhost"), 8080, "web", 80),
            ),
            (
                "0.0.0.0:8080:web:80",
                rule(Some("0.0.0.0"), 8080, "web", 80),
            ),
            ("*:8080:web:80", rule(Some("*"), 8080, "web", 80)),
            (":8080:web:80", rule(Some(""), 8080, "web", 80)),
            (
                "[::1]:8080:[fe80::1]:80",
                rule(Some("::1"), 8080, "fe80::1", 80),
            ),
            ("8080:[::1]:80", rule(None, 8080, "::1", 80)),
            (
                "  3000:localhost:3000  ",
                rule(None, 3000, "localhost", 3000),
            ),
        ];
        for (spec, expected) in cases {
            assert_eq!(spec.parse::<PortForward>(), Ok(expected), "{spec}");
        }
    }

    #[test]
    fn case_malformed_rule_is_rejected() {
        for spec in [
            "",
            "8080",
            "8080:web",
            "a:b:c:d:e",
            "0:web:80",
            "8080:web:0",
            "70000:web:80",
            "8080:web:http",
            "8080::80",
            "[::1:8080:web:80",
            "-1:web:80",
        ] {
            assert!(
                spec.parse::<PortForward>().is_err(),
                "'{spec}' should be rejected"
            );
        }
    }

    #[test]
    fn case_rule_round_trips_through_its_notation() {
        for spec in [
            "9443:127.0.0.1:9443",
            "localhost:8080:web:80",
            ":8080:web:80",
            "[::1]:8080:[fe80::1]:80",
        ] {
            let parsed: PortForward = spec.parse().expect("valid");
            assert_eq!(parsed.to_string(), spec);
        }
    }

    #[test]
    fn case_host_stores_its_forwards_in_the_ssh_notation() {
        let host = HostEntry {
            name: String::from("nas"),
            hostname: String::from("10.0.0.5"),
            local_forwards: vec![rule(None, 9443, "127.0.0.1", 9443)],
            tunnel_autostart: true,
            ..HostEntry::default()
        };
        let written = toml::to_string(&host).expect("serialize");
        assert!(
            written.contains("local_forwards = [\"9443:127.0.0.1:9443\"]"),
            "{written}"
        );
        assert!(written.contains("tunnel_autostart = true"), "{written}");

        let read: HostEntry = toml::from_str(&written).expect("deserialize");
        assert_eq!(read.local_forwards, host.local_forwards);
        assert!(read.tunnel_autostart);
    }

    #[test]
    fn case_unforwarded_host_leaves_hosts_toml_untouched() {
        let host: HostEntry =
            toml::from_str("name = \"web\"\nhostname = \"10.0.0.1\"\n").expect("parse");
        assert!(host.local_forwards.is_empty());
        assert!(!host.tunnel_autostart);

        let written = toml::to_string(&host).expect("serialize");
        assert!(!written.contains("local_forwards"), "{written}");
        assert!(!written.contains("tunnel_autostart"), "{written}");
    }

    #[test]
    fn case_only_a_tunnel_input_counts_as_a_change() {
        let before = HostEntry {
            name: String::from("nas"),
            hostname: String::from("10.0.0.5"),
            local_forwards: vec![rule(None, 9443, "127.0.0.1", 9443)],
            ..HostEntry::default()
        };

        let mut cosmetic = before.clone();
        cosmetic.tags = vec![String::from("home")];
        cosmetic.notes = Some(String::from("portainer"));
        cosmetic.tunnel_autostart = true;
        assert!(!forwards_differ(&before, &cosmetic));

        let mut moved = before.clone();
        moved
            .local_forwards
            .push(rule(None, 5432, "localhost", 5432));
        assert!(forwards_differ(&before, &moved));

        let mut readdressed = before.clone();
        readdressed.hostname = String::from("10.0.0.6");
        assert!(forwards_differ(&before, &readdressed));

        let mut narrowed = before.clone();
        narrowed.identities_only = true;
        assert!(forwards_differ(&before, &narrowed));
    }

    #[tokio::test]
    async fn case_port_in_use_fails_the_whole_tunnel_and_binds_nothing() {
        let taken = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let busy = taken.local_addr().expect("addr").port();
        let free = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let spare = free.local_addr().expect("addr").port();
        drop(free);

        let forwards = [
            rule(None, spare, "localhost", 80),
            rule(None, busy, "localhost", 80),
        ];
        let err = listen_all(&forwards)
            .await
            .expect_err("the busy port must fail");
        assert!(err.contains(&busy.to_string()), "{err}");

        // The forward that did get bound was freed together with the failure.
        TcpListener::bind(("127.0.0.1", spare))
            .await
            .expect("the spare port is free again");
    }
}
