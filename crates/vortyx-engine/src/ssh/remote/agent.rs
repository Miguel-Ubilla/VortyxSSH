//! Authenticating by means of the local SSH agent.

#[cfg(unix)]
use std::collections::HashSet;
#[cfg(unix)]
use std::sync::atomic::{AtomicBool, Ordering};
#[cfg(unix)]
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::Duration;

#[cfg(unix)]
use anyhow::{Context, anyhow};
#[cfg(unix)]
use russh::client::{self, Handle};
#[cfg(unix)]
use russh::keys::{HashAlg, PublicKey};
#[cfg(unix)]
use tokio::time;

// ---------------------------------------------------------------------------
// Implementation of the russh Handler
// ---------------------------------------------------------------------------

#[cfg(unix)]
use super::*;

/// Time the SSH agent is given to respond to the connect and to the key listing. An
/// agent that accepts but never replies must not hold up the entire login.
#[cfg(unix)]
pub(super) const AGENT_DEADLINE: Duration = Duration::from_secs(5);

/// Time that a single agent signature is allowed to take. It may be waiting for the user
/// (a confirm dialog, a PIN, Touch ID).
#[cfg(unix)]
pub(super) const SIGN_DEADLINE: Duration = Duration::from_secs(60);

/// Ceiling on the portion of one hop's login that belongs to the agent, meant for callers
/// that put a timer on the whole connect (so a slow but working agent is not mistaken for
/// a dead host).
pub(super) const AGENT_ALLOWANCE: Duration = Duration::from_secs(70);

/// Agent keys, indexed by fingerprint, whose signature was rejected or timed out.
/// Background logins skip them, so a confirm dialog that the user declined does
/// not reappear each time a poller reconnects.
#[cfg(unix)]
pub(super) fn declined_agent_keys() -> MutexGuard<'static, HashSet<String>> {
    static AGENT_REFUSED: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    AGENT_REFUSED
        .get_or_init(Mutex::default)
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
}

/// The entry of a key in [`declined_agent_keys`]. Certain agents never sign with SHA-1,
/// which only old servers request, so that refusal is recorded separately: other hosts
/// still receive the key.
#[cfg(unix)]
pub(super) fn decline_record(key: &PublicKey, hash: Option<HashAlg>) -> String {
    let fingerprint = digest_of(key);
    if key.algorithm().is_rsa() && hash.is_none() {
        format!("{fingerprint} ssh-rsa")
    } else {
        fingerprint
    }
}

/// Tries the agent's keys inside a task that owns the connection. A caller that gives
/// up halfway through a signature (a poller restarted, a tunnel stopped) merely detaches;
/// the task itself finishes within the signing limit.
///
/// It also gives back the keys that the server rejected, and the RSA hash if one was requested.
#[cfg(unix)]
pub(super) async fn login_via_agent(
    handle: Handle<TrustHandler>,
    user: &str,
    user_started: bool,
    identities: IdentityQueue,
    mut rsa: RsaDigest,
    no_method: &Arc<AtomicBool>,
) -> anyhow::Result<(Handle<TrustHandler>, bool, Vec<PublicKey>, RsaDigest)> {
    let user = user.to_string();
    let no_method = Arc::clone(no_method);
    tokio::spawn(async move {
        let mut handle = handle;
        let mut turned_down = Vec::new();
        let accepted = try_agent(
            &mut handle,
            &user,
            user_started,
            &identities,
            &mut turned_down,
            &mut rsa,
            &no_method,
        )
        .await
        .unwrap_or(false);
        (handle, accepted, turned_down, rsa)
    })
    .await
    .context("SSH agent login failed")
}

#[cfg(unix)]
pub(super) async fn try_agent(
    handle: &mut Handle<TrustHandler>,
    user: &str,
    user_started: bool,
    identities: &IdentityQueue,
    turned_down: &mut Vec<PublicKey>,
    rsa: &mut RsaDigest,
    no_method: &AtomicBool,
) -> anyhow::Result<bool> {
    use russh::keys::agent::AgentIdentity;

    let (agent, listed) = time::timeout(AGENT_DEADLINE, async {
        let mut agent = reach_agent().await?;
        let listed = agent
            .request_identities()
            .await
            .context("request agent identities")?;
        Ok::<_, anyhow::Error>((agent, listed))
    })
    .await
    .map_err(|_| anyhow!("SSH agent did not answer"))??;
    // Only plain keys: Vortyx SSH does not use certificates to log in.
    let listed = listed
        .into_iter()
        .filter_map(|identity| match identity {
            AgentIdentity::PublicKey { key, .. } => Some(key),
            AgentIdentity::Certificate { .. } => None,
        })
        .collect();

    let stalled = Arc::new(AtomicBool::new(false));
    let mut signer = AgentSigning {
        agent: Some(agent),
        failed: Arc::new(tokio::sync::Notify::new()),
        refused: false,
        stalled: Arc::clone(&stalled),
    };
    for pubkey in identities.arrange(listed) {
        let hash = rsa.pick_for(handle, &pubkey).await;
        if !user_started && declined_agent_keys().contains(&decline_record(&pubkey, hash)) {
            continue;
        }
        // New for each key: a refusal must not cut the attempt of the next key short.
        let failed = Arc::new(tokio::sync::Notify::new());
        signer.failed = Arc::clone(&failed);
        signer.refused = false;
        let result = {
            let attempt =
                handle.authenticate_publickey_with(user, pubkey.clone(), hash, &mut signer);
            tokio::pin!(attempt);
            tokio::select! {
                biased;
                done = &mut attempt => Some(done),
                () = failed.notified() => {
                    // russh received the buffer back unsigned, sent nothing, and is now
                    // waiting for a reply that will never arrive. Allow it to complete the
                    // hand-over of the buffer.
                    let _ = time::timeout(Duration::from_millis(100), &mut attempt).await;
                    None
                }
            }
        };
        match result {
            Some(Ok(client::AuthResult::Success)) => return Ok(true),
            // The agent declined to sign: the server never rejected this key.
            Some(Ok(result @ client::AuthResult::Failure { .. })) if !signer.refused => {
                mark_methods(&result, no_method);
                turned_down.push(pubkey)
            }
            Some(Ok(client::AuthResult::Failure { .. })) => {}
            Some(Err(_)) => {}
            None if stalled.load(Ordering::SeqCst) => {
                tracing::debug!("SSH agent stopped answering; trying other methods");
                return Ok(false);
            }
            // Rejected: the agent is healthy, and a subsequent key may sign.
            None => {}
        }
    }
    Ok(false)
}

#[cfg(unix)]
pub(super) async fn reach_agent()
-> anyhow::Result<russh::keys::agent::client::AgentClient<tokio::net::UnixStream>> {
    russh::keys::agent::client::AgentClient::connect_env()
        .await
        .context("connect to SSH agent")
}

/// Signs by way of the SSH agent, never leaving russh hanging.
///
/// russh considers a signer error final for the connection: it goes on waiting
/// for the signature and swallows every later auth request, so a single refused or
/// stalled signature froze the login. Returning the buffer unchanged makes
/// russh send nothing and continue, and [`try_agent`] proceeds to the
/// remaining methods.
#[cfg(unix)]
pub(super) struct AgentSigning {
    pub(super) agent: Option<russh::keys::agent::client::AgentClient<tokio::net::UnixStream>>,
    pub(super) failed: Arc<tokio::sync::Notify>,
    /// The agent did not sign with the current key.
    pub(super) refused: bool,
    /// Raised when a signature timed out: the agent is hung, not merely unwilling.
    pub(super) stalled: Arc<AtomicBool>,
}

#[cfg(unix)]
impl russh::Signer for AgentSigning {
    type Error = russh::AgentAuthError;

    async fn auth_sign(
        &mut self,
        key: &russh::keys::agent::AgentIdentity,
        hash_alg: Option<HashAlg>,
        to_sign: Vec<u8>,
    ) -> Result<Vec<u8>, Self::Error> {
        let mut signed = None;
        if let Some(agent) = self.agent.as_mut() {
            let request = agent.sign_request(key, hash_alg, to_sign.clone());
            match time::timeout(SIGN_DEADLINE, request).await {
                Ok(result) => signed = result.ok(),
                // After a timed-out request, the agent connection is left halfway through a reply.
                Err(_) => {
                    self.agent = None;
                    self.stalled.store(true, Ordering::SeqCst);
                }
            }
        }
        let entry = decline_record(&key.public_key(), hash_alg);
        match signed {
            Some(data) => {
                declined_agent_keys().remove(&entry);
                Ok(data)
            }
            None => {
                declined_agent_keys().insert(entry);
                self.refused = true;
                self.failed.notify_one();
                Ok(to_sign)
            }
        }
    }
}
