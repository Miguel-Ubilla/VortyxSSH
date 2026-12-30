//! Client handler for russh: verifies host keys (TOFU) and lends agent channels.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use anyhow::anyhow;
use russh::client::{self};
use russh::keys::{HashAlg, PublicKey, PublicKeyOrCertificate};
use tokio::sync::watch;

use crate::ssh::trust::{self, TrustVerdict};

// ---------------------------------------------------------------------------
// Implementation of the russh Handler
// ---------------------------------------------------------------------------

use super::*;

/// russh client handler used by every native SSH path: metrics, SFTP and
/// the terminal.
///
/// It checks the server's host key against `~/.ssh/known_hosts` (see
/// [`known_hosts`]). Hosts not seen before are recorded on the first connection
/// (trust on first use); keys that have changed are rejected.
pub(crate) struct TrustHandler {
    /// Hostname for the known_hosts lookup.
    pub(super) host: String,
    /// Port for the known_hosts lookup.
    pub(super) port: u16,
    /// Set when the server itself closes the session with a DISCONNECT, the way
    /// OpenSSH does after too many failed logins. If the link merely dies, it
    /// stays unset.
    pub(super) hung_up: Arc<AtomicBool>,
    /// Set when the server offers no login method that Vortyx SSH has: russh's
    /// NoAuthMethod on disconnect, or a rejected key that lists only other methods.
    pub(super) no_method: Arc<AtomicBool>,
    /// What the server's version string indicates regarding RSA key signatures.
    pub(super) rsa_sigs: Arc<Mutex<RsaSigPolicy>>,
    /// Fingerprint of a host key seen for the first time, and recorded, on this link.
    pub(super) fresh_fingerprint: Arc<Mutex<Option<String>>>,
    /// The reason the host key was rejected, meant for the user; russh on its own
    /// just says "Unknown server key".
    pub(super) refusal: Arc<Mutex<Option<String>>>,
    /// Tells if this connection lends out the local agent (`ssh -A`). Only a
    /// terminal's target does so; on any other, the agent channels are closed.
    pub(super) lends_agent: bool,
    /// Dropped together with the handler when the session ends, which wakes
    /// [`LinkProbe::ended`] and any agent channel still being carried. The agent is
    /// lent only on unix, so on other platforms it is merely dropped.
    #[cfg_attr(not(unix), allow(dead_code))]
    pub(super) ended: watch::Sender<()>,
}

/// Information that a connection's [`TrustHandler`] reports as it runs.
pub(super) struct LinkProbe {
    pub(super) hung_up: Arc<AtomicBool>,
    pub(super) no_method: Arc<AtomicBool>,
    pub(super) rsa_sigs: Arc<Mutex<RsaSigPolicy>>,
    pub(super) fresh_fingerprint: Arc<Mutex<Option<String>>>,
    pub(super) refusal: Arc<Mutex<Option<String>>>,
    /// Switches (to closed) when the session has finished.
    pub(super) ended: watch::Receiver<()>,
}

impl LinkProbe {
    pub(super) fn fresh_fingerprint(&self) -> Option<String> {
        self.fresh_fingerprint
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    /// Error for a failed handshake: a rejected host key states why,
    /// and so does a server that shares no algorithm.
    pub(super) fn explain_connect_error(&self, e: russh::Error) -> anyhow::Error {
        let refusal = self
            .refusal
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
        match (e, refusal) {
            (russh::Error::UnknownKey, Some(why)) => Declined(why).into(),
            (russh::Error::NoCommonAlgo { kind, theirs, .. }, _) => {
                anyhow!(no_shared_algorithm(&kind, &theirs))
            }
            #[cfg(target_os = "macos")]
            (russh::Error::IO(e), _) if e.kind() == std::io::ErrorKind::HostUnreachable => {
                anyhow!("SSH connection failed: {}", describe_io_error(&e))
            }
            (e, _) => anyhow::Error::new(e).context("SSH connection failed"),
        }
    }
}

/// The reason a TCP dial failed. On macOS "No route to host" can also appear
/// immediately when Local Network privacy blocks the app, so the message hints at that.
/// It is short and contains no ':' so a caller cutting at the first colon keeps the
/// whole line.
pub(crate) fn describe_io_error(e: &std::io::Error) -> String {
    if cfg!(target_os = "macos") && e.kind() == std::io::ErrorKind::HostUnreachable {
        format!(
            "{e}; Local Network privacy may be blocking this app or its terminal \
             (System Settings > Privacy & Security > Local Network)"
        )
    } else {
        e.to_string()
    }
}

/// Amount of a server's algorithm list that an error quotes.
pub(super) const OFFER_CAP: usize = 256;

/// Gives the kind of algorithm for which the server shares nothing, and what it
/// offers in its place. No ':' beyond the first, which is where frontends cut. The
/// list comes from the server, so just the characters used in algorithm names are
/// kept, and only a limited part of it.
pub(super) fn no_shared_algorithm(kind: &russh::AlgorithmKind, theirs: &[String]) -> String {
    let what = match kind {
        russh::AlgorithmKind::Kex => "key exchange method",
        russh::AlgorithmKind::Key => "host key type",
        russh::AlgorithmKind::Cipher => "cipher",
        russh::AlgorithmKind::Mac => "MAC",
        russh::AlgorithmKind::Compression => "compression",
    };
    let mut offer = String::new();
    // The ext-info and strict KEX markers do not name any method.
    for name in theirs
        .iter()
        .filter(|name| !name.starts_with("ext-info-") && !name.starts_with("kex-strict-"))
    {
        let name: String = name
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || "@.-_+".contains(*c))
            .take(OFFER_CAP)
            .collect();
        if name.is_empty() {
            continue;
        }
        if !offer.is_empty() && offer.len() + name.len() > OFFER_CAP {
            offer.push_str(", ...");
            break;
        }
        if !offer.is_empty() {
            offer.push_str(", ");
        }
        offer.push_str(&name);
    }
    if offer.is_empty() {
        format!("SSH connection failed: no common {what}")
    } else {
        format!("SSH connection failed: no common {what}; the server offers {offer}")
    }
}

impl client::Handler for TrustHandler {
    type Error = russh::Error;

    async fn kex_done(
        &mut self,
        _: Option<&[u8]>,
        _: &russh::Names,
        session: &mut client::Session,
    ) -> Result<(), Self::Error> {
        *self
            .rsa_sigs
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) =
            rsa_policy_for(session.remote_sshid());
        Ok(())
    }

    async fn check_server_key(
        &mut self,
        server_public_key: &PublicKeyOrCertificate,
    ) -> Result<bool, Self::Error> {
        // No certificate type is requested, hence a server is unable to present one.
        let PublicKeyOrCertificate::PublicKey {
            key: server_public_key,
            ..
        } = server_public_key
        else {
            return Ok(false);
        };
        let fingerprint = digest_of(server_public_key);
        let refusal = match trust::verify_host_key(&self.host, self.port, server_public_key) {
            TrustVerdict::Known => return Ok(true),
            // Unseen host — store the key (trust on first use) so that a later
            // key change gets detected, then accept. Storing it is
            // best-effort: a connection must not fail merely because
            // known_hosts cannot be written.
            TrustVerdict::Unknown => {
                tracing::warn!(
                    host = %self.host,
                    port = self.port,
                    "Accepting unknown host key for {} (Trust On First Use)", self.host
                );
                match trust::remember_host_key(&self.host, self.port, server_public_key) {
                    Ok(()) => tracing::info!(
                        host = %self.host,
                        port = self.port,
                        "recorded new host key in known_hosts"
                    ),
                    Err(e) => tracing::warn!(
                        host = %self.host,
                        error = %e,
                        "could not record host key in known_hosts"
                    ),
                }
                *self
                    .fresh_fingerprint
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(fingerprint);
                return Ok(true);
            }
            // The key recorded earlier has changed — refuse; a MITM is possible.
            TrustVerdict::Changed {
                file,
                pinned,
                legacy,
            } => {
                tracing::warn!(
                    host = %self.host,
                    port = self.port,
                    "server key mismatch in known_hosts — possible MITM attack, refusing connection"
                );
                trust::mismatch_notice(
                    &self.host,
                    self.port,
                    server_public_key,
                    &file,
                    &pinned,
                    legacy,
                )
            }
            // known_hosts is unreadable or corrupt — fail closed instead of
            // accepting an unverified key.
            TrustVerdict::Unreadable(file, e) => {
                tracing::warn!(
                    host = %self.host,
                    error = %e,
                    "known_hosts check failed; refusing connection"
                );
                trust::corrupt_notice(&self.host, self.port, &file, &e)
            }
        };
        *self
            .refusal
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(refusal);
        Ok(false)
    }

    async fn disconnected(
        &mut self,
        reason: client::DisconnectReason<Self::Error>,
    ) -> Result<(), Self::Error> {
        match reason {
            client::DisconnectReason::ReceivedDisconnect(_) => {
                self.hung_up.store(true, Ordering::SeqCst);
                Ok(())
            }
            client::DisconnectReason::Error(e) => {
                if matches!(e, russh::Error::NoAuthMethod) {
                    self.no_method.store(true, Ordering::SeqCst);
                }
                Err(e)
            }
        }
    }

    // Must never be an Err: that would terminate the whole connection, terminal included.
    #[cfg_attr(not(unix), allow(unused_variables))]
    async fn server_channel_open_agent_forward(
        &mut self,
        channel: russh::Channel<client::Msg>,
        reply: client::ChannelOpenHandle,
        _session: &mut client::Session,
    ) -> Result<(), Self::Error> {
        if self.lends_agent {
            reply.accept().await;
            // The proxy requires the session loop that this callback is blocking.
            #[cfg(unix)]
            tokio::spawn(offer_agent(channel, self.ended.subscribe()));
        } else {
            // ssh(1) also refuses these: a server requesting an agent that nobody
            // offered could be going after the keys inside it.
            tracing::warn!(host = %self.host, "server opened an agent channel that was not offered; refused it");
            reply
                .reject(russh::ChannelOpenFailure::AdministrativelyProhibited)
                .await;
        }
        Ok(())
    }
}

/// SHA-256 fingerprint of a key, formatted the way ssh(1) prints it.
pub(super) fn digest_of(key: &PublicKey) -> String {
    key.fingerprint(HashAlg::Sha256).to_string()
}

/// Relays a single forwarded agent channel to the local agent, as `ssh -A` does, and
/// only for as long as the session lasts: an agent that never replies would otherwise
/// keep the task and its socket occupied until it exits.
///
/// It finishes with an EOF, never a close: the server closes after it has seen it.
#[cfg(unix)]
pub(super) async fn offer_agent(
    mut channel: russh::Channel<client::Msg>,
    mut ended: watch::Receiver<()>,
) {
    let agent = match std::env::var_os("SSH_AUTH_SOCK") {
        Some(path) => tokio::net::UnixStream::connect(path).await,
        None => Err(std::io::ErrorKind::NotFound.into()),
    };
    let carried = match agent {
        Ok(mut agent) => {
            let writer = channel.make_writer();
            let mut remote = tokio::io::join(channel.make_reader(), writer);
            tokio::select! {
                carried = tokio::io::copy_bidirectional(&mut remote, &mut agent) => {
                    carried.map(drop)
                }
                // The session has ended, and the channel along with it.
                _ = ended.changed() => return,
            }
        }
        Err(e) => Err(e),
    };
    // A copy that finished cleanly has sent its EOF already.
    if let Err(e) = carried {
        tracing::debug!(error = %e, "could not lend the SSH agent");
        let _ = channel.eof().await;
    }
}
