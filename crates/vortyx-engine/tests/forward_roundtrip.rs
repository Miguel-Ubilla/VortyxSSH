//! End-to-end port forwarding, tested against an SSH server running in-process.
//!
//! The server accepts a single password and opens `direct-tcpip` channels to loopback
//! targets, so each tunnel here performs a genuine handshake, authentication and
//! channel traffic with no system `sshd` involved. A relay placed between the tunnel
//! and the server plays the network, which lets a test cut it.

use std::net::SocketAddr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, Once};
use std::time::Duration;

use russh::Channel;
use russh::keys::{Algorithm, PrivateKey};
use russh::server::{self, Auth, ChannelOpenHandle, Msg, Session};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc;
use tokio::task::{JoinHandle, JoinSet};

use vortyx_engine::notices::EngineEvent;
use vortyx_engine::ssh::entry::HostEntry;
use vortyx_engine::ssh::forwarding::{ForwardState, ForwardSupervisor, PortForward};

const PASSWORD: &str = "tunnel-test";
/// A password to which the server responds by dropping the connection in mid-login.
const DROPS_THE_LINE: &str = "drop-the-line";

/// Stops trust-on-first-use from touching the real `~/.ssh/known_hosts`, and keeps the
/// local agent's keys out of the login.
fn isolate_home() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let home = tempfile::tempdir().expect("tempdir").keep();
        // SAFETY: executed a single time within the Once/OnceLock initialiser, ahead of any environment read by this test binary.
        unsafe {
            std::env::set_var("HOME", &home);
            std::env::set_var("USERPROFILE", &home);
            std::env::remove_var("SSH_AUTH_SOCK");
        }
    });
}

// ---------------------------------------------------------------------------
// The SSH server
// ---------------------------------------------------------------------------

#[derive(Clone, Default)]
struct TestServer {
    /// Its own session after it is running, used to hang up on a client like OpenSSH does.
    session: Arc<Mutex<Option<server::Handle>>>,
}

impl server::Handler for TestServer {
    type Error = russh::Error;

    async fn auth_password(&mut self, _user: &str, password: &str) -> Result<Auth, Self::Error> {
        if password == DROPS_THE_LINE {
            return Err(russh::Error::Disconnect);
        }
        Ok(if password == PASSWORD {
            Auth::Accept
        } else {
            Auth::reject()
        })
    }

    /// Every key gets rejected, after which the server hangs up — like OpenSSH once
    /// MaxAuthTries is exceeded.
    async fn auth_publickey(
        &mut self,
        _user: &str,
        _key: russh::server::VerifiedPublicKey<'_>,
    ) -> Result<Auth, Self::Error> {
        if let Some(session) = self.session.lock().unwrap().clone() {
            tokio::spawn(async move {
                let reason = russh::Disconnect::ProtocolError;
                let text = String::from("Too many authentication failures");
                let _ = session.disconnect(reason, text, String::new()).await;
            });
        }
        Ok(Auth::reject())
    }

    async fn channel_open_direct_tcpip(
        &mut self,
        channel: Channel<Msg>,
        host_to_connect: &str,
        port_to_connect: u32,
        _originator_address: &str,
        _originator_port: u32,
        reply: ChannelOpenHandle,
        _session: &mut Session,
    ) -> Result<(), Self::Error> {
        // As sshd does, reject the channel if the target gives no answer.
        let target = format!("{host_to_connect}:{port_to_connect}");
        let Ok(mut socket) = TcpStream::connect(target).await else {
            return Ok(());
        };
        reply.accept().await;
        tokio::spawn(async move {
            let mut stream = channel.into_stream();
            let _ = tokio::io::copy_bidirectional(&mut socket, &mut stream).await;
        });
        Ok(())
    }
}

/// A newly generated Ed25519 key.
fn ed25519() -> PrivateKey {
    PrivateKey::random(&mut russh::keys::key::safe_rng(), Algorithm::Ed25519).expect("ed25519 key")
}

/// SSH server listening on a loopback port, together with its host key.
async fn ssh_server() -> (SocketAddr, PrivateKey) {
    let key = ed25519();
    let mut config = server::Config::default();
    config.keys = vec![key.clone()];
    config.auth_rejection_time = Duration::ZERO;
    config.auth_rejection_time_initial = Some(Duration::ZERO);
    let config = Arc::new(config);
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("addr");
    tokio::spawn(async move {
        while let Ok((socket, _)) = listener.accept().await {
            let handler = TestServer::default();
            if let Ok(running) =
                server::run_stream(Arc::clone(&config), socket, handler.clone()).await
            {
                *handler.session.lock().unwrap() = Some(running.handle());
            }
        }
    });
    (addr, key)
}

/// A target service that returns anything it receives, with `tag` as a prefix.
async fn echo_service(tag: &'static str) -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let port = listener.local_addr().expect("addr").port();
    tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            tokio::spawn(async move {
                let mut buf = [0u8; 256];
                while let Ok(n) = socket.read(&mut buf).await {
                    if n == 0 {
                        break;
                    }
                    let reply = [tag.as_bytes(), &buf[..n]].concat();
                    if socket.write_all(&reply).await.is_err() {
                        break;
                    }
                }
            });
        }
    });
    port
}

/// A target service that writes `len` bytes to every connecting client, then idles.
async fn bulk_service(len: usize) -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let port = listener.local_addr().expect("addr").port();
    tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            tokio::spawn(async move {
                let _ = socket.write_all(&vec![b'x'; len]).await;
                let _ = socket.read(&mut [0u8; 1]).await;
            });
        }
    });
    port
}

// ---------------------------------------------------------------------------
// The intermediate network
// ---------------------------------------------------------------------------

/// TCP relay towards the SSH server that a test can shut down and restore on the
/// same port, which is how a network drop appears to the client.
struct Link {
    port: u16,
    server: SocketAddr,
    dials: Arc<AtomicUsize>,
    relay: Mutex<Option<JoinHandle<()>>>,
}

impl Link {
    async fn to(server: SocketAddr) -> Arc<Self> {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let link = Arc::new(Self {
            port: listener.local_addr().expect("addr").port(),
            server,
            dials: Arc::new(AtomicUsize::new(0)),
            relay: Mutex::new(None),
        });
        link.serve(listener);
        link
    }

    fn serve(&self, listener: TcpListener) {
        let (server, dials) = (self.server, Arc::clone(&self.dials));
        let relay = tokio::spawn(async move {
            // Dropped along with the relay, hence a cut also breaks the live connections.
            let mut pipes = JoinSet::new();
            while let Ok((mut client, _)) = listener.accept().await {
                dials.fetch_add(1, Ordering::SeqCst);
                pipes.spawn(async move {
                    if let Ok(mut upstream) = TcpStream::connect(server).await {
                        let _ = tokio::io::copy_bidirectional(&mut client, &mut upstream).await;
                    }
                });
            }
        });
        *self.relay.lock().unwrap() = Some(relay);
    }

    /// Breaks all connections and stops responding.
    fn cut(&self) {
        if let Some(relay) = self.relay.lock().unwrap().take() {
            relay.abort();
        }
    }

    /// Responds again, using the same port.
    async fn restore(&self) {
        let listener = TcpListener::bind(("127.0.0.1", self.port))
            .await
            .expect("rebind the link");
        self.serve(listener);
    }

    fn dials(&self) -> usize {
        self.dials.load(Ordering::SeqCst)
    }
}

// ---------------------------------------------------------------------------
// Helper functions
// ---------------------------------------------------------------------------

/// A loopback port on which nothing is currently listening.
async fn unused_port() -> u16 {
    let probe = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    probe.local_addr().expect("addr").port()
}

fn forward(local: u16, target: u16) -> PortForward {
    format!("{local}:127.0.0.1:{target}")
        .parse()
        .expect("valid rule")
}

fn host(name: &str, port: u16, password: &str, forwards: Vec<PortForward>) -> HostEntry {
    HostEntry {
        name: name.to_string(),
        hostname: String::from("127.0.0.1"),
        user: String::from("tester"),
        port,
        password: Some(password.to_string()),
        local_forwards: forwards,
        ..HostEntry::default()
    }
}

/// Tunnel statuses as reported by the manager, stored separately for each host so
/// that waiting on one never consumes another's; errors are stored as well.
struct Statuses {
    rx: mpsc::Receiver<EngineEvent>,
    held: Vec<(String, ForwardState)>,
    errors: Vec<String>,
}

impl Statuses {
    /// A manager together with the statuses it reports.
    fn manager() -> (ForwardSupervisor, Self) {
        let (tx, rx) = mpsc::channel(64);
        (
            ForwardSupervisor::new(tx),
            Self {
                rx,
                held: Vec::new(),
                errors: Vec::new(),
            },
        )
    }

    /// Next status reported by the tunnel of `name`.
    async fn next(&mut self, name: &str) -> ForwardState {
        if let Some(i) = self.held.iter().position(|(host, _)| host == name) {
            return self.held.remove(i).1;
        }
        loop {
            match self.recv().await {
                EngineEvent::ForwardStateChanged(host, status) if host == name => return status,
                EngineEvent::ForwardStateChanged(host, status) => self.held.push((host, status)),
                EngineEvent::Fault(message) => self.errors.push(message),
                _ => {}
            }
        }
    }

    /// Next error reported by the manager.
    async fn error(&mut self) -> String {
        loop {
            if !self.errors.is_empty() {
                return self.errors.remove(0);
            }
            match self.recv().await {
                EngineEvent::ForwardStateChanged(host, status) => self.held.push((host, status)),
                EngineEvent::Fault(message) => self.errors.push(message),
                _ => {}
            }
        }
    }

    async fn recv(&mut self) -> EngineEvent {
        tokio::time::timeout(Duration::from_secs(30), self.rx.recv())
            .await
            .expect("an event within 30s")
            .expect("the manager is alive")
    }

    /// Discards statuses of `name` until one matches, then returns that one.
    async fn until(&mut self, name: &str, wanted: impl Fn(&ForwardState) -> bool) -> ForwardState {
        loop {
            let status = self.next(name).await;
            if wanted(&status) {
                return status;
            }
        }
    }
}

/// Transmits `message` via the local port and gives back the reply.
async fn round_trip(port: u16, message: &str) -> String {
    let mut socket = TcpStream::connect(("127.0.0.1", port))
        .await
        .expect("connect");
    socket.write_all(message.as_bytes()).await.expect("write");
    let mut buf = vec![0u8; 256];
    let n = tokio::time::timeout(Duration::from_secs(10), socket.read(&mut buf))
        .await
        .expect("a reply within 10s")
        .expect("read");
    String::from_utf8_lossy(&buf[..n]).into_owned()
}

/// Tells if anything is listening on the loopback `port`. It binds as the tunnel
/// does, so connections still in TIME_WAIT on a freed port are not counted.
async fn is_bound(port: u16) -> bool {
    TcpListener::bind(("127.0.0.1", port)).await.is_err()
}

// ---------------------------------------------------------------------------
// Test cases
// ---------------------------------------------------------------------------

/// Multiple hosts simultaneously, each with multiple ports — the layout requested in #89.
#[tokio::test]
async fn verifies_several_hosts_each_forward_several_ports() {
    isolate_home();
    let (server, _) = ssh_server().await;
    let (web, db, cache) = (
        echo_service("web:").await,
        echo_service("db:").await,
        echo_service("cache:").await,
    );
    let (web_local, db_local, cache_local) = (
        unused_port().await,
        unused_port().await,
        unused_port().await,
    );

    let (mut tunnels, mut statuses) = Statuses::manager();
    tunnels.launch(host(
        "app",
        server.port(),
        PASSWORD,
        vec![forward(web_local, web), forward(db_local, db)],
    ));
    tunnels.launch(host(
        "cache",
        server.port(),
        PASSWORD,
        vec![forward(cache_local, cache)],
    ));

    assert_eq!(statuses.next("app").await, ForwardState::Connecting);
    assert_eq!(statuses.next("app").await, ForwardState::Up);
    statuses.until("cache", |s| *s == ForwardState::Up).await;

    let (a, b, c) = tokio::join!(
        round_trip(web_local, "one"),
        round_trip(db_local, "two"),
        round_trip(cache_local, "three"),
    );
    assert_eq!(
        (a.as_str(), b.as_str(), c.as_str()),
        ("web:one", "db:two", "cache:three")
    );

    // Concurrent connections on a single port each receive their own channel.
    let parallel: Vec<_> = (0..8)
        .map(|i| tokio::spawn(round_trip(web_local, if i % 2 == 0 { "x" } else { "y" })))
        .collect();
    for (i, reply) in parallel.into_iter().enumerate() {
        let expected = if i % 2 == 0 { "web:x" } else { "web:y" };
        assert_eq!(reply.await.expect("join"), expected);
    }
    assert!(tunnels.is_active("app") && tunnels.is_active("cache"));
}

/// A connection that dropped is redialled automatically, and the local port is
/// kept throughout so nothing else can grab it.
#[tokio::test]
async fn case_dropped_connection_comes_back_with_its_ports() {
    isolate_home();
    let (server, _) = ssh_server().await;
    let link = Link::to(server).await;
    let target = echo_service("").await;
    let local = unused_port().await;

    let (mut tunnels, mut statuses) = Statuses::manager();
    tunnels.launch(host(
        "flaky",
        link.port,
        PASSWORD,
        vec![forward(local, target)],
    ));
    statuses.until("flaky", |s| *s == ForwardState::Up).await;
    assert_eq!(round_trip(local, "before").await, "before");

    link.cut();
    let status = statuses
        .until("flaky", |s| matches!(s, ForwardState::Retrying(_)))
        .await;
    assert_eq!(
        status,
        ForwardState::Retrying(String::from("connection lost"))
    );
    assert!(
        is_bound(local).await,
        "the port is held while the link is down"
    );

    // Before the link comes back, at least one redial fails against the dead link.
    statuses
        .until(
            "flaky",
            |s| matches!(s, ForwardState::Retrying(r) if r != "connection lost"),
        )
        .await;
    link.restore().await;

    statuses.until("flaky", |s| *s == ForwardState::Up).await;
    assert_eq!(round_trip(local, "after").await, "after");
}

/// When a login is refused, the tunnel ends rather than retrying.
#[tokio::test]
async fn case_rejected_password_fails_without_a_retry() {
    isolate_home();
    let (server, _) = ssh_server().await;
    let link = Link::to(server).await;
    let local = unused_port().await;

    let (mut tunnels, mut statuses) = Statuses::manager();
    tunnels.launch(host("typo", link.port, "wrong", vec![forward(local, 9)]));

    assert_eq!(statuses.next("typo").await, ForwardState::Connecting);
    match statuses.next("typo").await {
        ForwardState::Failed(reason) => {
            assert!(reason.contains("authentication failed"), "{reason}")
        }
        other => panic!("expected Failed, got {other:?}"),
    }

    assert_no_redial(&link).await;
    assert!(!tunnels.is_active("typo"));
    assert!(
        !is_bound(local).await,
        "a failed tunnel lets go of its ports"
    );
}

/// A link that dies in the middle of the login counts as a network fault and not a
/// refusal: the tunnel carries on dialling.
#[tokio::test]
async fn case_connection_lost_during_login_is_retried() {
    isolate_home();
    let (server, _) = ssh_server().await;
    let link = Link::to(server).await;

    let (mut tunnels, mut statuses) = Statuses::manager();
    tunnels.launch(host(
        "cut",
        link.port,
        DROPS_THE_LINE,
        vec![forward(unused_port().await, 9)],
    ));

    assert_eq!(statuses.next("cut").await, ForwardState::Connecting);
    for _ in 0..2 {
        let status = statuses.next("cut").await;
        assert!(matches!(status, ForwardState::Retrying(_)), "{status:?}");
    }
    assert!(link.dials() >= 2);
    assert!(tunnels.is_active("cut"));
}

/// A server that rejects the login and hangs up is refusing it, not losing the
/// link — a retry is precisely what gets a client banned.
#[tokio::test]
async fn case_server_that_hangs_up_after_a_rejection_is_not_redialled() {
    isolate_home();
    let (server, _) = ssh_server().await;
    let link = Link::to(server).await;
    let key = tempfile::NamedTempFile::new().expect("key file");
    russh::keys::encode_pkcs8_pem(&ed25519(), key.as_file()).expect("write key");

    let (mut tunnels, mut statuses) = Statuses::manager();
    let mut maxed = host(
        "maxed",
        link.port,
        "wrong",
        vec![forward(unused_port().await, 9)],
    );
    maxed.identity_file = Some(key.path().to_string_lossy().into_owned());
    tunnels.launch(maxed);

    assert_eq!(statuses.next("maxed").await, ForwardState::Connecting);
    let status = statuses.next("maxed").await;
    assert!(matches!(status, ForwardState::Failed(_)), "{status:?}");
    assert_no_redial(&link).await;
}

/// A login takes two connections at most — the refused one, and another that
/// finds out whether keyboard-interactive accepts the password — and nothing after.
async fn assert_no_redial(link: &Link) {
    let dials = link.dials();
    assert!(dials <= 2, "{dials} connections for one login");
    tokio::time::sleep(Duration::from_secs(3)).await;
    assert_eq!(link.dials(), dials, "a refused login must not be retried");
}

/// A locked key does not count as a refusal: the tunnel requests the passphrase once and
/// keeps its ports, without redialling, until the key gets unlocked.
#[tokio::test]
async fn case_locked_key_waits_for_its_passphrase() {
    isolate_home();
    let (server, _) = ssh_server().await;
    let link = Link::to(server).await;
    let local = unused_port().await;
    let dir = tempfile::tempdir().expect("tempdir");
    let key = dir.path().join("locked");
    let key_path = key.to_str().expect("utf-8 path").to_string();
    let keygen = std::process::Command::new("ssh-keygen")
        .args(["-q", "-t", "ed25519", "-f", &key_path, "-N", "sesame"])
        .status()
        .expect("this test needs ssh-keygen on PATH");
    assert!(keygen.success());

    let (mut tunnels, mut statuses) = Statuses::manager();
    let mut locked = host("locked", link.port, "wrong", vec![forward(local, 9)]);
    locked.identity_file = Some(key_path.clone());
    tunnels.launch(locked);

    assert_eq!(statuses.next("locked").await, ForwardState::Connecting);
    match statuses.next("locked").await {
        ForwardState::Retrying(reason) => {
            assert!(reason.contains("requires a passphrase"), "{reason}")
        }
        other => panic!("expected Retrying, got {other:?}"),
    }
    let dials = link.dials();
    assert!(dials <= 2, "{dials} connections for one login");
    tokio::time::sleep(Duration::from_secs(3)).await;
    assert_eq!(link.dials(), dials, "a locked key must not be redialled");
    assert!(
        is_bound(local).await,
        "the tunnel keeps its ports while it waits"
    );
    // Reported as canonical, yet using the drive form on Windows (no `\\?\` prefix).
    let canonical = std::fs::canonicalize(&key).expect("canonical path");
    let canonical = canonical.to_string_lossy();
    let expected = canonical.strip_prefix(r"\\?\").unwrap_or(&canonical);
    match statuses.rx.try_recv() {
        Ok(EngineEvent::PassphraseNeeded {
            host_name,
            key_path,
        }) => {
            assert_eq!(host_name, "locked");
            assert_eq!(key_path, expected);
        }
        other => panic!("expected a passphrase prompt, got {other:?}"),
    }
    assert!(statuses.rx.try_recv().is_err(), "the prompt is sent once");

    vortyx_engine::ssh::keyring::unlock_key(&key_path, "sesame").expect("unlock");
    // The server rejects every key and hangs up, so this dial is refused —
    // following one extra connection for the saved password, which the hang-up cut short.
    statuses
        .until("locked", |s| matches!(s, ForwardState::Failed(_)))
        .await;
    let redials = link.dials() - dials;
    assert!(
        (1..=2).contains(&redials),
        "the unlock redials at once: {redials}"
    );
}

/// A host key that stops matching `known_hosts` is refused permanently.
#[tokio::test]
async fn case_changed_host_key_fails_without_a_retry() {
    isolate_home();
    let (server, _) = ssh_server().await;
    let impostor = ed25519().public_key().clone();
    let known_hosts = std::env::home_dir()
        .expect("home")
        .join(".ssh")
        .join("known_hosts");
    russh::keys::known_hosts::learn_known_hosts_path(
        "127.0.0.1",
        server.port(),
        &impostor,
        &known_hosts,
    )
    .expect("record the old key");

    let (mut tunnels, mut statuses) = Statuses::manager();
    tunnels.launch(host(
        "moved",
        server.port(),
        PASSWORD,
        vec![forward(unused_port().await, 9)],
    ));

    match statuses
        .until("moved", |s| !matches!(s, ForwardState::Connecting))
        .await
    {
        ForwardState::Failed(reason) => assert!(
            reason.contains("has changed") && reason.contains(&*known_hosts.to_string_lossy()),
            "{reason}"
        ),
        other => panic!("expected Failed, got {other:?}"),
    }
}

/// A port that is already in use makes the tunnel fail ahead of any dial.
#[tokio::test]
async fn case_busy_port_fails_before_dialling() {
    isolate_home();
    let (server, _) = ssh_server().await;
    let link = Link::to(server).await;
    let squatter = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let busy = squatter.local_addr().expect("addr").port();

    let (mut tunnels, mut statuses) = Statuses::manager();
    tunnels.launch(host("clash", link.port, PASSWORD, vec![forward(busy, 9)]));

    match statuses.next("clash").await {
        ForwardState::Failed(reason) => assert!(reason.contains(&busy.to_string()), "{reason}"),
        other => panic!("expected Failed, got {other:?}"),
    }
    assert_eq!(link.dials(), 0);
}

/// Stopping reports it and releases the ports immediately.
#[tokio::test]
async fn verifies_stopping_releases_the_ports() {
    isolate_home();
    let (server, _) = ssh_server().await;
    let target = echo_service("").await;
    let local = unused_port().await;

    let (mut tunnels, mut statuses) = Statuses::manager();
    tunnels.launch(host(
        "once",
        server.port(),
        PASSWORD,
        vec![forward(local, target)],
    ));
    statuses.until("once", |s| *s == ForwardState::Up).await;

    tunnels.halt("once");
    assert_eq!(statuses.next("once").await, ForwardState::Stopped);
    assert!(!is_bound(local).await);
    assert!(!tunnels.is_active("once"));
}

/// All forwards of a host share one SSH connection, so a local client that stops
/// reading must not stall the others (such as a paused download in a browser).
#[tokio::test]
async fn case_client_that_stops_reading_holds_up_no_other_forward() {
    isolate_home();
    let (server, _) = ssh_server().await;
    let bulk = bulk_service(32 << 20).await;
    let echo = echo_service("echo:").await;
    let (bulk_local, echo_local) = (unused_port().await, unused_port().await);

    let (mut tunnels, mut statuses) = Statuses::manager();
    tunnels.launch(host(
        "busy",
        server.port(),
        PASSWORD,
        vec![forward(bulk_local, bulk), forward(echo_local, echo)],
    ));
    statuses.until("busy", |s| *s == ForwardState::Up).await;

    let _stalled = TcpStream::connect(("127.0.0.1", bulk_local))
        .await
        .expect("connect");
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert_eq!(round_trip(echo_local, "ping").await, "echo:ping");
    tunnels.halt("busy");
}

/// A connection that the server fails to open is closed and reported, whereas the
/// tunnel itself remains up for the forwards that work.
#[tokio::test]
async fn case_forward_the_server_cannot_open_is_reported() {
    isolate_home();
    let (server, _) = ssh_server().await;
    let (working, nothing_there) = (echo_service("").await, unused_port().await);
    let (good, bad) = (unused_port().await, unused_port().await);

    let (mut tunnels, mut statuses) = Statuses::manager();
    tunnels.launch(host(
        "half",
        server.port(),
        PASSWORD,
        vec![forward(good, working), forward(bad, nothing_there)],
    ));
    statuses.until("half", |s| *s == ForwardState::Up).await;

    let mut socket = TcpStream::connect(("127.0.0.1", bad))
        .await
        .expect("connect");
    let mut buf = [0u8; 16];
    let read = tokio::time::timeout(Duration::from_secs(10), socket.read(&mut buf)).await;
    assert!(
        matches!(read, Ok(Ok(0)) | Ok(Err(_))),
        "the local socket is closed"
    );
    let error = statuses.error().await;
    assert!(
        error.contains("'half'") && error.contains(&bad.to_string()),
        "{error}"
    );

    assert_eq!(round_trip(good, "still").await, "still");
    assert!(tunnels.is_active("half"));
}

/// A start immediately following a stop takes the ports over from the stopping run
/// rather than competing with it for them, and the statuses arrive in order.
#[tokio::test]
async fn case_start_right_after_a_stop_takes_the_ports_over() {
    isolate_home();
    let (server, _) = ssh_server().await;
    let target = echo_service("").await;
    let local = unused_port().await;

    let (mut tunnels, mut statuses) = Statuses::manager();
    let rule = host(
        "again",
        server.port(),
        PASSWORD,
        vec![forward(local, target)],
    );
    tunnels.launch(rule.clone());
    statuses.until("again", |s| *s == ForwardState::Up).await;

    tunnels.halt("again");
    assert!(!tunnels.is_active("again"));
    tunnels.launch(rule);
    assert_eq!(statuses.next("again").await, ForwardState::Stopped);
    assert_eq!(statuses.next("again").await, ForwardState::Connecting);
    assert_eq!(statuses.next("again").await, ForwardState::Up);
    assert_eq!(round_trip(local, "back").await, "back");
}

/// An edit restarts a running tunnel with the new rules; cosmetic edits and hosts
/// that were never started are left untouched.
#[tokio::test]
async fn case_edit_restarts_only_the_tunnel_it_touches() {
    isolate_home();
    let (server, _) = ssh_server().await;
    let (old_target, new_target) = (echo_service("old:").await, echo_service("new:").await);
    let (old_local, new_local) = (unused_port().await, unused_port().await);

    let (mut tunnels, mut statuses) = Statuses::manager();
    let before = host(
        "svc",
        server.port(),
        PASSWORD,
        vec![forward(old_local, old_target)],
    );
    tunnels.launch(before.clone());
    statuses.until("svc", |s| *s == ForwardState::Up).await;

    let mut cosmetic = before.clone();
    cosmetic.notes = Some(String::from("renamed the notes only"));
    let idle = host(
        "idle",
        server.port(),
        PASSWORD,
        vec![forward(unused_port().await, 9)],
    );
    tunnels.reconcile(&[cosmetic, idle]);
    assert!(!tunnels.is_active("idle"), "sync never starts a tunnel");
    assert_eq!(round_trip(old_local, "a").await, "old:a");

    let mut edited = before.clone();
    edited.local_forwards = vec![forward(new_local, new_target)];
    tunnels.reconcile(&[edited]);
    assert_eq!(statuses.next("svc").await, ForwardState::Stopped);
    assert_eq!(statuses.next("svc").await, ForwardState::Connecting);
    assert_eq!(statuses.next("svc").await, ForwardState::Up);
    assert_eq!(round_trip(new_local, "b").await, "new:b");
    assert!(
        !is_bound(old_local).await,
        "the dropped rule's port is free"
    );

    // When a host disappears, its tunnel goes with it.
    tunnels.reconcile(&[]);
    assert_eq!(statuses.next("svc").await, ForwardState::Stopped);
}
