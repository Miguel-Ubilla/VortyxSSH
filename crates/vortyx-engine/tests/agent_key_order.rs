//! The agent keys that a login offers, tested against a server that counts them: an
//! agent with many keys exhausted the server's `MaxAuthTries` before the host's own
//! key got its turn.
#![cfg(unix)]

use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use russh::Channel;
use russh::keys::{Algorithm, PrivateKey, PublicKey};
use russh::server::{
    self, Auth, ChannelOpenHandle, Msg, PublicKeyOffer, Session, VerifiedPublicKey,
};
use tokio::net::TcpListener;

use vortyx_engine::ssh::entry::HostEntry;
use vortyx_engine::ssh::remote::RemoteSession;

/// Keys of the agent, in the order it lists them. The server accepts only the last one.
const KEYS: [&str; 4] = ["work", "github", "old-vps", "app01"];

/// A dedicated home, plus an agent holding [`KEYS`] whose private files no longer exist,
/// like a password manager's agent. The home is returned.
fn setup() -> &'static Path {
    static HOME: OnceLock<(PathBuf, Mutex<Child>)> = OnceLock::new();
    &HOME
        .get_or_init(|| {
            let home = tempfile::tempdir().expect("tempdir").keep();
            // SAFETY: executed a single time within the Once/OnceLock initialiser, ahead of any environment read by this test binary.
            unsafe {
                std::env::set_var("HOME", &home);
                std::env::set_var("USERPROFILE", &home);
            }
            let socket = home.join("agent.sock");
            // The agent stays alive as long as its command, which blocks on a pipe that
            // is closed when this process exits.
            let agent = Command::new("ssh-agent")
                .arg("-a")
                .arg(&socket)
                .args(["sh", "-c", "read -r _"])
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .spawn()
                .expect("these tests need ssh-agent on PATH");
            let started = Instant::now();
            while !socket.exists() {
                assert!(
                    started.elapsed() < Duration::from_secs(5),
                    "ssh-agent did not start"
                );
                std::thread::sleep(Duration::from_millis(20));
            }
            for name in KEYS {
                let key = home.join(name);
                let made = Command::new("ssh-keygen")
                    .args(["-q", "-t", "ed25519", "-N", ""])
                    .arg("-f")
                    .arg(&key)
                    .status()
                    .expect("these tests need ssh-keygen on PATH");
                assert!(made.success());
                let added = Command::new("ssh-add")
                    .arg("-q")
                    .arg(&key)
                    .env("SSH_AUTH_SOCK", &socket)
                    .status()
                    .expect("these tests need ssh-add on PATH");
                assert!(added.success());
            }
            // The app01 key has an unencrypted copy that doubles as the default key, which a
            // login could present once more from its file after the agent's copy.
            let ssh = home.join(".ssh");
            std::fs::create_dir(&ssh).expect("create .ssh");
            std::fs::copy(home.join("app01"), ssh.join("id_ed25519")).expect("copy the key");
            // The app01 key retains its private file, encrypted, for the test that extracts
            // the public half from it.
            let reencrypted = Command::new("ssh-keygen")
                .args(["-q", "-p", "-P", "", "-N", "secret", "-f"])
                .arg(home.join("app01"))
                .status()
                .expect("ssh-keygen");
            assert!(reencrypted.success());
            for name in &KEYS[..3] {
                std::fs::remove_file(home.join(name)).expect("drop the private key");
            }
            // SAFETY: executed a single time within the Once/OnceLock initialiser, ahead of any environment read by this test binary.
            unsafe {
                std::env::set_var("SSH_AUTH_SOCK", &socket);
            }
            (home, Mutex::new(agent))
        })
        .0
}

fn public(name: &str) -> PublicKey {
    russh::keys::load_public_key(setup().join(format!("{name}.pub"))).expect("public key")
}

/// Takes `recall` and rejects any other key, logging every offer.
#[derive(Clone)]
struct Server {
    accepted: Option<PublicKey>,
    offers: Arc<Mutex<Vec<PublicKey>>>,
}

impl server::Handler for Server {
    type Error = russh::Error;

    async fn auth_publickey_offered(
        &mut self,
        _user: &str,
        offer: PublicKeyOffer<'_>,
    ) -> Result<Auth, Self::Error> {
        self.offers.lock().unwrap().push(offer.public_key.clone());
        Ok(self.verdict(offer.public_key))
    }

    async fn auth_publickey(
        &mut self,
        _user: &str,
        key: VerifiedPublicKey<'_>,
    ) -> Result<Auth, Self::Error> {
        Ok(self.verdict(key.public_key))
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
}

impl Server {
    fn verdict(&self, key: &PublicKey) -> Auth {
        // Only the key material is compared: the comment is in the file, not sent on the wire.
        if self.accepted.as_ref().map(PublicKey::key_data) == Some(key.key_data()) {
            Auth::Accept
        } else {
            Auth::reject()
        }
    }
}

/// Listens on a loopback port; gives back the address and the offers it observed.
async fn serve(accepted: Option<PublicKey>) -> (SocketAddr, Arc<Mutex<Vec<PublicKey>>>) {
    let offers = Arc::new(Mutex::new(Vec::new()));
    let server = Server {
        accepted,
        offers: Arc::clone(&offers),
    };
    let mut config = server::Config::default();
    config.keys = vec![
        PrivateKey::random(&mut russh::keys::key::safe_rng(), Algorithm::Ed25519)
            .expect("host key"),
    ];
    config.auth_rejection_time = Duration::ZERO;
    config.auth_rejection_time_initial = Some(Duration::ZERO);
    let config = Arc::new(config);
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("addr");
    tokio::spawn(async move {
        while let Ok((socket, _)) = listener.accept().await {
            let _ = server::run_stream(Arc::clone(&config), socket, server.clone()).await;
        }
    });
    (addr, offers)
}

fn host(name: &str, addr: SocketAddr, identity_file: &str, identities_only: bool) -> HostEntry {
    HostEntry {
        name: name.to_string(),
        hostname: addr.ip().to_string(),
        port: addr.port(),
        user: name.to_string(),
        identity_file: Some(setup().join(identity_file).to_string_lossy().into_owned()),
        identities_only,
        ..HostEntry::default()
    }
}

fn names(offers: &Mutex<Vec<PublicKey>>) -> Vec<&'static str> {
    offers
        .lock()
        .unwrap()
        .iter()
        .map(|key| {
            KEYS.into_iter()
                .find(|name| public(name).key_data() == key.key_data())
                .unwrap_or("?")
        })
        .collect()
}

/// The reported case: `IdentityFile` points to the `.pub` of a key that only the agent has.
#[tokio::test]
async fn case_identity_files_agent_key_goes_first() {
    setup();
    let (addr, offers) = serve(Some(public("app01"))).await;
    RemoteSession::establish(&host("pub-file", addr, "app01.pub", false))
        .await
        .expect("the matching agent key logs in");
    assert_eq!(names(&offers), ["app01"]);
}

/// An encrypted private key lacking a `.pub` next to it still identifies its agent key.
#[tokio::test]
async fn case_encrypted_identity_file_is_matched_without_its_passphrase() {
    let home = setup();
    let copy = home.join("app01-copy");
    std::fs::copy(home.join("app01"), &copy).expect("copy the key");
    let (addr, offers) = serve(Some(public("app01"))).await;
    RemoteSession::establish(&host("encrypted", addr, "app01-copy", false))
        .await
        .expect("the matching agent key logs in");
    assert_eq!(names(&offers), ["app01"]);
}

/// When IdentitiesOnly is absent, the remaining agent keys still follow, in the agent's order.
#[tokio::test]
async fn verifies_other_agent_keys_follow_the_matching_one() {
    setup();
    let (addr, offers) = serve(None).await;
    let _ = RemoteSession::establish(&host("all-keys", addr, "app01.pub", false)).await;
    assert_eq!(names(&offers), ["app01", "work", "github", "old-vps"]);
}

/// Under IdentitiesOnly a rejected key is the final one offered: no other agent key,
/// no second attempt from the identity file, no default key.
#[tokio::test]
async fn verifies_identities_only_offers_nothing_else() {
    setup();
    let (addr, offers) = serve(None).await;
    let result = RemoteSession::establish(&host("only", addr, "app01", true)).await;
    assert!(result.is_err());
    assert_eq!(names(&offers), ["app01"]);
}

/// A key that the server rejected via the agent is not offered again from its
/// file, whether as the identity file or as a default key: every refusal is
/// counted against the server's MaxAuthTries.
#[tokio::test]
async fn case_refused_agent_key_is_not_offered_again_from_its_file() {
    setup();
    let (addr, offers) = serve(None).await;
    let _ = RemoteSession::establish(&host("once", addr, ".ssh/id_ed25519", false)).await;
    assert_eq!(names(&offers), ["app01", "work", "github", "old-vps"]);
}
