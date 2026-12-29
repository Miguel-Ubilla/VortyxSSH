//! End-to-end logins against an SSH server running in-process, which is able to turn
//! the password method and keyboard-interactive on and off.
//!
//! On unix each test runs with an SSH agent that has a single key; the server accepts
//! it, yet the agent declines to sign with it, so every login also takes the path
//! in which a refused signature must not leave the connection stuck.

use std::net::SocketAddr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, Once};
use std::time::Duration;

use russh::keys::{Algorithm, PrivateKey};
use russh::server::{self, Auth, ChannelOpenHandle, Msg, Response, Session};
use russh::{Channel, ChannelId};
use tokio::net::TcpListener;
use tokio::sync::mpsc;

use vortyx_engine::notices::EngineEvent;
use vortyx_engine::ssh::entry::HostEntry;
use vortyx_engine::ssh::remote::RemoteSession;
use vortyx_engine::ssh::shell::ShellRegistry;

const PASSWORD: &str = "login-test";

/// Stops trust-on-first-use from touching the real `~/.ssh`, and launches the agent.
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
        #[cfg(unix)]
        refusing_agent(&home);
    });
}

/// An ssh-agent that holds one key for which it requests confirmation, having nothing
/// to ask with — so it declines every signature.
#[cfg(unix)]
fn refusing_agent(home: &std::path::Path) {
    use std::process::Command;
    let socket = home.join("agent.sock");
    let key = home.join("agent_key");
    let started = Command::new("ssh-agent")
        .arg("-a")
        .arg(&socket)
        .env_remove("SSH_ASKPASS")
        .env_remove("DISPLAY")
        .output()
        .expect("these tests need ssh-agent on PATH");
    assert!(started.status.success(), "ssh-agent failed to start");
    let keygen = Command::new("ssh-keygen")
        .args(["-q", "-t", "ed25519", "-N", ""])
        .arg("-f")
        .arg(&key)
        .status()
        .expect("these tests need ssh-keygen on PATH");
    assert!(keygen.success());
    let added = Command::new("ssh-add")
        .arg("-q")
        .arg("-c")
        .arg(&key)
        .env("SSH_AUTH_SOCK", &socket)
        .status()
        .expect("these tests need ssh-add on PATH");
    assert!(added.success());
    // SAFETY: executed a single time within the Once/OnceLock initialiser, ahead of any environment read by this test binary.
    unsafe {
        std::env::set_var("SSH_AUTH_SOCK", &socket);
    }
}

// ---------------------------------------------------------------------------
// SSH server
// ---------------------------------------------------------------------------

/// What the server accepts, and what it observed.
#[derive(Clone, Default)]
struct Server {
    password_method: bool,
    /// Keyboard-interactive using this prompt; `None` means it is not offered.
    kbd_prompt: Option<&'static str>,
    connections: Arc<AtomicUsize>,
    /// Requests made through the password method, whether or not the method is on.
    password_tries: Arc<AtomicUsize>,
    /// All the keyboard-interactive answers sent to it.
    kbd_answers: Arc<Mutex<Vec<String>>>,
}

impl server::Handler for Server {
    type Error = russh::Error;

    async fn auth_password(&mut self, _user: &str, password: &str) -> Result<Auth, Self::Error> {
        self.password_tries.fetch_add(1, Ordering::SeqCst);
        Ok(if self.password_method && password == PASSWORD {
            Auth::Accept
        } else {
            Auth::reject()
        })
    }

    async fn auth_keyboard_interactive<'a>(
        &'a mut self,
        _user: &str,
        _submethods: &str,
        response: Option<Response<'a>>,
    ) -> Result<Auth, Self::Error> {
        let Some(prompt) = self.kbd_prompt else {
            return Ok(Auth::reject());
        };
        let Some(response) = response else {
            return Ok(Auth::Partial {
                name: "".into(),
                instructions: "".into(),
                prompts: vec![(prompt.into(), false)].into(),
            });
        };
        let answers: Vec<String> = response
            .map(|a| String::from_utf8_lossy(&a).into_owned())
            .collect();
        let accepted = answers == [PASSWORD];
        self.kbd_answers.lock().unwrap().extend(answers);
        Ok(if accepted {
            Auth::Accept
        } else {
            Auth::reject()
        })
    }

    // All keys are declined (the agent's only after being asked to sign).
    async fn auth_publickey(
        &mut self,
        _user: &str,
        _key: russh::server::VerifiedPublicKey<'_>,
    ) -> Result<Auth, Self::Error> {
        Ok(Auth::reject())
    }

    async fn channel_open_session(
        &mut self,
        _channel: Channel<Msg>,
        reply: ChannelOpenHandle,
        _session: &mut Session,
    ) -> Result<(), Self::Error> {
        reply.accept().await;
        Ok(())
    }

    async fn shell_request(
        &mut self,
        channel: ChannelId,
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        session.data(channel, &b"logged-in\r\n"[..])
    }
}

/// A newly made host key for a test server.
fn host_key() -> PrivateKey {
    PrivateKey::random(&mut russh::keys::key::safe_rng(), Algorithm::Ed25519).expect("host key")
}

/// Runs `server` on a loopback port.
async fn serve(server: Server) -> SocketAddr {
    let mut config = server::Config::default();
    config.keys = vec![host_key()];
    config.auth_rejection_time = Duration::ZERO;
    config.auth_rejection_time_initial = Some(Duration::ZERO);
    let config = Arc::new(config);
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("addr");
    tokio::spawn(async move {
        while let Ok((socket, _)) = listener.accept().await {
            server.connections.fetch_add(1, Ordering::SeqCst);
            let _ = server::run_stream(Arc::clone(&config), socket, server.clone()).await;
        }
    });
    addr
}

/// Takes the name of the test, which doubles as its user: what a login learns is stored
/// by user@host:port, and a later test's server may be given the same port.
fn host(name: &str, addr: SocketAddr, password: Option<&str>) -> HostEntry {
    HostEntry {
        name: name.to_string(),
        hostname: addr.ip().to_string(),
        port: addr.port(),
        user: name.to_string(),
        password: password.map(str::to_string),
        ..HostEntry::default()
    }
}

// ---------------------------------------------------------------------------
// Saved passwords
// ---------------------------------------------------------------------------

/// A server that disables the password method (a UniFi console) accepts the
/// saved password through keyboard-interactive, and the following login stops
/// trying the password method first.
#[tokio::test]
async fn case_saved_password_gets_in_by_keyboard_interactive() {
    isolate_home();
    let server = Server {
        kbd_prompt: Some("Password: "),
        ..Server::default()
    };
    let addr = serve(server.clone()).await;
    let udm = host("udm", addr, Some(PASSWORD));

    RemoteSession::establish(&udm)
        .await
        .expect("first login")
        .hang_up()
        .await;
    assert_eq!(server.password_tries.load(Ordering::SeqCst), 1);

    RemoteSession::establish(&udm).await.expect("second login");
    assert_eq!(
        server.password_tries.load(Ordering::SeqCst),
        1,
        "the method that works is remembered"
    );
}

/// A saved password that was refused is sent a single time per login. Discovering that
/// the server lacks keyboard-interactive costs one extra connection, one time only.
#[tokio::test]
async fn case_refused_password_is_sent_once_per_login() {
    isolate_home();
    let server = Server {
        password_method: true,
        ..Server::default()
    };
    let addr = serve(server.clone()).await;
    let typo = host("typo", addr, Some("wrong"));

    let e = RemoteSession::establish(&typo).await.expect_err("refused");
    assert!(format!("{e:#}").contains("authentication failed"), "{e:#}");
    assert_eq!(server.password_tries.load(Ordering::SeqCst), 1);
    assert_eq!(server.connections.load(Ordering::SeqCst), 2);

    RemoteSession::establish(&typo)
        .await
        .expect_err("refused again");
    assert_eq!(server.password_tries.load(Ordering::SeqCst), 2);
    assert_eq!(server.connections.load(Ordering::SeqCst), 3);
}

/// The password is not given as the answer to a prompt for a one-time code.
#[tokio::test]
async fn case_code_prompt_never_gets_the_password() {
    isolate_home();
    let server = Server {
        kbd_prompt: Some("Verification code: "),
        ..Server::default()
    };
    let addr = serve(server.clone()).await;

    let e = RemoteSession::establish(&host("otp", addr, Some(PASSWORD)))
        .await
        .expect_err("no way in");
    assert!(format!("{e:#}").contains("verification code"), "{e:#}");
    assert!(
        !server
            .kbd_answers
            .lock()
            .unwrap()
            .iter()
            .any(|a| a == PASSWORD),
        "the password went to a code prompt"
    );
}

/// Neither key nor password: the error states it, with the hint ahead of any ':'
/// (frontends split there).
#[tokio::test]
async fn case_login_with_nothing_to_try_says_what_is_missing() {
    isolate_home();
    let addr = serve(Server {
        password_method: true,
        ..Server::default()
    })
    .await;

    let e = RemoteSession::establish(&host("bare", addr, None))
        .await
        .expect_err("no way in");
    let message = e.to_string();
    let head = message.split(':').next().unwrap_or_default();
    assert!(head.contains("no password is saved"), "{message}");
}

/// A server whose sole method is one that Vortyx SSH lacks (Kerberos's
/// gssapi-with-mic) reports that once it declines a key, rather than receiving a
/// password that nobody could log in with.
#[tokio::test]
async fn a_server_with_no_method_vtx_has_says_so() {
    isolate_home();
    let mut config = server::Config::default();
    config.keys = vec![host_key()];
    config.methods = russh::MethodSet::from(&[russh::MethodKind::GssapiWithMic][..]);
    config.auth_rejection_time = Duration::ZERO;
    config.auth_rejection_time_initial = Some(Duration::ZERO);
    let config = Arc::new(config);
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("addr");
    tokio::spawn(async move {
        while let Ok((socket, _)) = listener.accept().await {
            let _ = server::run_stream(Arc::clone(&config), socket, Server::default()).await;
        }
    });
    let dir = tempfile::tempdir().expect("tempdir");
    let key = dir.path().join("id_ed25519");
    host_key()
        .write_openssh_file(&key, russh::keys::ssh_key::LineEnding::LF)
        .expect("write key");

    let host = HostEntry {
        identity_file: Some(key.to_string_lossy().into_owned()),
        ..host("kerberos", addr, Some(PASSWORD))
    };
    let e = RemoteSession::establish(&host)
        .await
        .expect_err("no way in");
    assert!(
        e.to_string()
            .contains("offers no login method Vortyx SSH supports"),
        "{e:#}"
    );
}

// ---------------------------------------------------------------------------
// The terminal prompts
// ---------------------------------------------------------------------------

async fn screen_contains(pty: &ShellRegistry, id: u64, text: &str) -> bool {
    for _ in 0..100 {
        if let Some(parser) = pty.screen_for(id)
            && parser.lock().unwrap().screen().contents().contains(text)
        {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    false
}

/// A terminal requests the password inside the tab, reports when one is refused, and
/// logs in with the following one — over the same keyboard-interactive connection.
#[tokio::test]
async fn case_terminal_asks_for_the_password_in_the_tab() {
    isolate_home();
    let server = Server {
        kbd_prompt: Some("Password: "),
        ..Server::default()
    };
    let addr = serve(server.clone()).await;
    let (tx, mut rx) = mpsc::channel::<EngineEvent>(256);
    tokio::spawn(async move { while rx.recv().await.is_some() {} });

    let mut pty = ShellRegistry::new();
    let id = pty
        .spawn(&host("term", addr, None), 80, 24, tx)
        .expect("open");
    let login = format!("term@{}'s password:", addr.ip());
    assert!(screen_contains(&pty, id, &login).await, "no prompt");

    pty.send_input(id, b"wrong\r").expect("write");
    assert!(
        screen_contains(&pty, id, "Permission denied, please try again.").await,
        "no retry"
    );
    pty.send_input(id, format!("{PASSWORD}\r").as_bytes())
        .expect("write");
    assert!(screen_contains(&pty, id, "logged-in").await, "no shell");

    assert!(
        !pty.screen_for(id)
            .expect("session")
            .lock()
            .unwrap()
            .screen()
            .contents()
            .contains(PASSWORD),
        "the password is never echoed"
    );
    assert_eq!(
        server.connections.load(Ordering::SeqCst),
        2,
        "the keys' connection, and one keyboard-interactive connection for both answers"
    );
}
