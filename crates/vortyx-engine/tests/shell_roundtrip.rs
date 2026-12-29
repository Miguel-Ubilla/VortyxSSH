//! The byte stream of the terminal from end to end, run against an in-process SSH server
//! that accepts input through a small window and echoes it back in small writes, the way
//! a tty does.

use std::net::SocketAddr;
use std::sync::{Arc, Once};
use std::time::Duration;

use russh::keys::{Algorithm, PrivateKey};
use russh::server::{self, Auth, ChannelOpenHandle, Msg, Session};
use russh::{Channel, ChannelId};
use tokio::net::TcpListener;
use tokio::sync::mpsc;
use tokio::time::timeout;

use vortyx_engine::notices::EngineEvent;
use vortyx_engine::ssh::entry::HostEntry;
use vortyx_engine::ssh::shell::ShellRegistry;

const PASSWORD: &str = "terminal-test";

/// Keeps trust-on-first-use away from the real `~/.ssh`, and stops the local agent's keys
/// from being used in the login.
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

#[derive(Clone)]
struct Echo;

impl server::Handler for Echo {
    type Error = russh::Error;

    async fn auth_password(&mut self, _user: &str, password: &str) -> Result<Auth, Self::Error> {
        Ok(if password == PASSWORD {
            Auth::Accept
        } else {
            Auth::reject()
        })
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

    async fn data(
        &mut self,
        channel: ChannelId,
        data: &[u8],
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        for piece in data.chunks(64) {
            session.data(channel, piece.to_vec())?;
        }
        Ok(())
    }
}

/// Listens on a loopback port with a receive window the size of Dropbear's.
async fn serve() -> SocketAddr {
    let key = PrivateKey::random(&mut russh::keys::key::safe_rng(), Algorithm::Ed25519)
        .expect("host key");
    let mut config = server::Config::default();
    config.keys = vec![key];
    config.window_size = 24 * 1024;
    config.auth_rejection_time = Duration::ZERO;
    config.auth_rejection_time_initial = Some(Duration::ZERO);
    let config = Arc::new(config);
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("addr");
    tokio::spawn(async move {
        while let Ok((socket, _)) = listener.accept().await {
            let _ = server::run_stream(Arc::clone(&config), socket, Echo).await;
        }
    });
    addr
}

/// A paste far larger than the window of the server comes back complete while the terminal
/// is still writing it, and the tab can still be closed. The pump waits for window space on
/// each write; were the echo queued behind it, the window update would never be read.
#[tokio::test]
async fn case_paste_larger_than_the_window_is_echoed_back() {
    isolate_home();
    let addr = serve().await;
    let host = HostEntry {
        name: String::from("echo"),
        hostname: addr.ip().to_string(),
        port: addr.port(),
        user: String::from("tester"),
        password: Some(PASSWORD.to_string()),
        ..HostEntry::default()
    };

    let (raw_tx, mut raw_rx) = mpsc::channel(256);
    let (tx, mut events) = mpsc::channel(64);
    let (exited_tx, mut exited) = mpsc::unbounded_channel();
    // Drain the output nudges the way a frontend would, keeping the exits.
    tokio::spawn(async move {
        while let Some(event) = events.recv().await {
            if let EngineEvent::ShellClosed(id) = event {
                let _ = exited_tx.send(id);
            }
        }
    });

    let mut ptys = ShellRegistry::with_byte_tap(raw_tx);
    let id = ptys.spawn(&host, 80, 24, tx).expect("open");
    // The two ways a paste arrives: the 8 KiB pieces of the desktop app, and a single write.
    let paste = vec![b'p'; 256 * 1024];
    for piece in paste.chunks(8 * 1024) {
        ptys.send_input(id, piece).expect("write");
    }
    ptys.send_input(id, &paste).expect("write");

    let mut echoed = 0;
    while echoed < 2 * paste.len() {
        let (_, bytes) = timeout(Duration::from_secs(20), raw_rx.recv())
            .await
            .unwrap_or_else(|_| panic!("echo stalled at {echoed} bytes"))
            .expect("the session is alive");
        echoed += bytes.iter().filter(|&&b| b == b'p').count();
    }

    ptys.terminate(id);
    let ended = timeout(Duration::from_secs(10), exited.recv())
        .await
        .expect("the session ends when closed");
    assert_eq!(ended, Some(id));
}
