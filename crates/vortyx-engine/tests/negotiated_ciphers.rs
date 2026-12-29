//! End-to-end negotiation of algorithms, tested against an in-process SSH server
//! that offers nothing beyond what a test specifies.

use std::borrow::Cow;
use std::net::SocketAddr;
use std::sync::{Arc, Once};
use std::time::Duration;

use russh::keys::{Algorithm, PrivateKey};
use russh::server::{self, Auth, ChannelOpenHandle, Msg, Session};
use russh::{Channel, ChannelId, Preferred, cipher, compression, kex, mac};
use tokio::net::TcpListener;

use vortyx_engine::ssh::entry::HostEntry;
use vortyx_engine::ssh::remote::RemoteSession;

const PASSWORD: &str = "algorithms-test";

/// Stops trust-on-first-use from touching the real `~/.ssh`, and keeps the keys of
/// the local agent out of the login.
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

/// Accepts the password and replies `ok` to each command.
#[derive(Clone)]
struct Server;

impl server::Handler for Server {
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

    async fn exec_request(
        &mut self,
        channel: ChannelId,
        _data: &[u8],
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        session.data(channel, &b"ok\n"[..])?;
        session.exit_status_request(channel, 0)?;
        session.eof(channel)?;
        session.close(channel)
    }
}

/// Listens on a loopback port, offering nothing but `preferred_algorithms`.
async fn serve(preferred: Preferred) -> SocketAddr {
    let key = PrivateKey::random(&mut russh::keys::key::safe_rng(), Algorithm::Ed25519)
        .expect("host key");
    let mut config = server::Config::default();
    config.keys = vec![key];
    config.preferred = preferred;
    config.auth_rejection_time = Duration::ZERO;
    config.auth_rejection_time_initial = Some(Duration::ZERO);
    let config = Arc::new(config);
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("addr");
    tokio::spawn(async move {
        while let Ok((socket, _)) = listener.accept().await {
            let _ = server::run_stream(Arc::clone(&config), socket, Server).await;
        }
    });
    addr
}

fn host(name: &str, addr: SocketAddr) -> HostEntry {
    HostEntry {
        name: name.to_string(),
        hostname: addr.ip().to_string(),
        port: addr.port(),
        user: name.to_string(),
        password: Some(PASSWORD.to_string()),
        ..HostEntry::default()
    }
}

/// Logs into a server that offers nothing but `preferred_algorithms` and executes a command on it.
async fn runs_a_command(name: &str, preferred: Preferred) {
    isolate_home();
    let addr = serve(preferred).await;
    let session = RemoteSession::establish(&host(name, addr))
        .await
        .expect("login");
    let output = session.run_line("true").await.expect("command");
    assert_eq!(output, "ok\n");
}

/// Network equipment like Cisco NX-OS combines aes-ctr solely with hmac-sha1.
#[tokio::test]
async fn case_server_with_only_hmac_sha1_connects() {
    let preferred = Preferred {
        cipher: Cow::Borrowed(&[cipher::AES_128_CTR]),
        mac: Cow::Borrowed(&[mac::HMAC_SHA1]),
        ..Preferred::DEFAULT
    };
    runs_a_command("hmac-sha1", preferred).await;
}

#[tokio::test]
async fn case_server_that_always_compresses_connects() {
    let preferred = Preferred {
        compression: Cow::Borrowed(&[compression::ZLIB]),
        ..Preferred::DEFAULT
    };
    runs_a_command("zlib", preferred).await;
}

/// Cisco RoomOS accepts no key exchange other than NIST ECDH, and handles strict KEX the
/// way OpenSSH 9.6 and later do.
#[tokio::test]
async fn case_server_with_only_nist_ecdh_connects() {
    for curve in [
        kex::ECDH_SHA2_NISTP256,
        kex::ECDH_SHA2_NISTP384,
        kex::ECDH_SHA2_NISTP521,
    ] {
        let preferred = Preferred {
            kex: Cow::Owned(vec![
                curve,
                kex::EXTENSION_SUPPORT_AS_SERVER,
                kex::EXTENSION_OPENSSH_STRICT_KEX_AS_SERVER,
            ]),
            ..Preferred::DEFAULT
        };
        runs_a_command(curve.as_ref(), preferred).await;
    }
}

/// Nor does it accept any cipher except aes128-gcm.
#[tokio::test]
async fn case_server_with_only_aes128_gcm_connects() {
    let preferred = Preferred {
        cipher: Cow::Borrowed(&[cipher::AES_128_GCM]),
        ..Preferred::DEFAULT
    };
    runs_a_command("aes128-gcm", preferred).await;
}

/// Logs into a server that offers nothing but `preferred_algorithms`, none of which are ours,
/// and gives back the reason it failed.
async fn fails(name: &str, preferred: Preferred) -> String {
    isolate_home();
    let addr = serve(preferred).await;
    let e = RemoteSession::establish(&host(name, addr))
        .await
        .expect_err("no algorithm in common");
    format!("{e:#}")
}

/// A server newer than OpenSSH 9.6 includes strict KEX markers in its list of methods:
/// the error mentions the methods, not a marker.
#[tokio::test]
async fn case_key_exchange_mismatch_names_the_servers_methods() {
    let preferred = Preferred {
        kex: Cow::Borrowed(&[
            kex::DH_G1_SHA1,
            kex::EXTENSION_SUPPORT_AS_SERVER,
            kex::EXTENSION_OPENSSH_STRICT_KEX_AS_SERVER,
        ]),
        ..Preferred::DEFAULT
    };
    assert_eq!(
        fails("kex-mismatch", preferred).await,
        "SSH connection failed: no common key exchange method; \
         the server offers diffie-hellman-group1-sha1"
    );
}

#[tokio::test]
async fn case_cipher_mismatch_names_the_servers_ciphers() {
    let preferred = Preferred {
        cipher: Cow::Borrowed(&[cipher::AES_128_CBC]),
        ..Preferred::DEFAULT
    };
    assert_eq!(
        fails("cipher-mismatch", preferred).await,
        "SSH connection failed: no common cipher; the server offers aes128-cbc"
    );
}
