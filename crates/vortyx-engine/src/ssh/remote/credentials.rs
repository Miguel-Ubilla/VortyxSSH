//! Authentication of a single hop: attempts with password, key and agent, in sequence.

use std::future::Future;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use anyhow::anyhow;
use russh::client::Handle;
use russh::keys::PublicKey;

use crate::ssh::entry::HostEntry;
use crate::ssh::keyring::{self};
use crate::ssh::secrets::{self, AskRequest, LoginMethod, SecretSource, Unanswered};

// ---------------------------------------------------------------------------
// Implementation of the russh Handler
// ---------------------------------------------------------------------------

use super::*;

/// Authenticates the `first` connection as `host` (passwords remembered under
/// `key`), turning a refusal into an error. `dial` opens one more connection
/// to the same hop, which keyboard-interactive needs.
pub(super) async fn conclude_login<F, Fut>(
    first: Reached,
    host: &HostEntry,
    key: &str,
    dial: F,
    passwords: &mut PasswordPlan<'_>,
) -> anyhow::Result<Handle<TrustHandler>>
where
    F: Fn() -> Fut,
    Fut: Future<Output = anyhow::Result<Reached>>,
{
    let Reached { handle, link, .. } = first;
    let asking = matches!(passwords, PasswordPlan::Ask(_));
    let rsa_sigs = *link
        .rsa_sigs
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let (handle, keys) = sign_in(handle, host, asking, rsa_sigs, &link.no_method).await?;
    let encrypted_key = match keys {
        KeyVerdict::Accepted => return Ok(handle),
        KeyVerdict::Rejected { encrypted_key } => encrypted_key,
    };
    let mut first = Reached {
        handle,
        link,
        settled: false,
        broken: false,
    };
    let no_method = |first: &Reached| first.link.no_method.load(Ordering::SeqCst);
    if no_method(&first) || (first.is_closed().await && no_method(&first)) {
        return Err(Declined(format!(
            "SSH authentication failed for {}: the server offers no login method Vortyx SSH supports",
            host.name
        ))
        .into());
    }

    // This is the server login password and never a key passphrase, and it is tried
    // last: Vortyx SSH steers users towards keys. A password typed in this session goes
    // first, being newer than a saved one — but never to a host key seen for the first
    // time on this connection: that is not the server it was typed for.
    let fresh_fingerprint = first.link.fresh_fingerprint();
    let typed = match passwords {
        PasswordPlan::Remembered | PasswordPlan::Ask(_) if fresh_fingerprint.is_none() => {
            secrets::recall(key)
        }
        _ => None,
    };
    let saved = match passwords {
        PasswordPlan::KeysOnly => None,
        _ => host.password.clone(),
    }
    .filter(|p| typed.as_ref() != Some(p));
    let known = typed.is_some() || saved.is_some();
    let mut refused = Vec::new();
    let mut spare = None;
    for (password, was_typed) in typed
        .map(|p| (p, true))
        .into_iter()
        .chain(saved.map(|p| (p, false)))
    {
        match present_credentials(&mut first, &mut spare, &dial, host, key, &password).await {
            KeyOffer::Here => return Ok(login_with_password(host, first.handle)),
            KeyOffer::There(handle) => return Ok(login_with_password(host, handle)),
            KeyOffer::Rejected => {
                if was_typed {
                    secrets::discard(key, &password);
                }
                refused.push(password);
            }
            KeyOffer::Unavailable(e) => return Err(e),
        }
    }

    // The host is configured with a locked identity file, so its passphrase is
    // asked before any password (#97). A locked default key does not delay a
    // password prompt — this server may not even accept that key.
    let locked = match encrypted_key {
        Some((path, true)) => return Err(NeedsPassphrase::new(path, key).into()),
        Some((path, false)) => Some(path),
        None => None,
    };

    if let PasswordPlan::Ask(ask) = passwords {
        let asked = request_password(
            &mut **ask,
            &mut first,
            &mut spare,
            &dial,
            host,
            key,
            &refused,
            fresh_fingerprint.as_deref(),
        )
        .await?;
        let refusal = match asked {
            Answer::In(KeyOffer::There(handle)) => return Ok(login_with_password(host, handle)),
            Answer::In(_) => return Ok(login_with_password(host, first.handle)),
            Answer::Unanswered(Unanswered::Cancelled) => {
                format!("SSH login cancelled for {}", host.name)
            }
            Answer::Unanswered(Unanswered::TimedOut) => format!(
                "SSH login to {} gave up waiting for the password",
                host.name
            ),
            Answer::Refused => format!("SSH authentication failed for {}", host.name),
        };
        // No password was accepted: the key that was skipped may still work (#97).
        return Err(match locked {
            Some(path) => NeedsPassphrase::new(path, key).into(),
            None => Declined(refusal).into(),
        });
    }

    if let Some(path) = locked {
        return Err(NeedsPassphrase::new(path, key).into());
    }
    if !known && !matches!(passwords, PasswordPlan::KeysOnly) {
        return Err(PasswordAbsent::new(key, &host.name).into());
    }

    let message = format!("SSH authentication failed for {}", host.name);
    // Each attempt treats a dropped link as "not accepted". A connection that has
    // vanished counts as a refusal only when the server itself hung up, as OpenSSH
    // does after too many failed logins.
    if first.is_closed().await && !first.link.hung_up.load(Ordering::SeqCst) {
        return Err(anyhow!(message));
    }
    Err(Declined(message).into())
}

/// Outcome of asking the user.
pub(super) enum Answer {
    /// A password was accepted: [`KeyOffer::Here`] or [`KeyOffer::There`].
    In(KeyOffer),
    /// All the answers were refused.
    Refused,
    Unanswered(Unanswered),
}

/// Prompts the user for the password, at most [`PASSWORD_ATTEMPTS`] times.
#[allow(clippy::too_many_arguments)]
pub(super) async fn request_password<F, Fut>(
    ask: &mut dyn SecretSource,
    first: &mut Reached,
    spare: &mut Option<Reached>,
    dial: &F,
    host: &HostEntry,
    key: &str,
    refused: &[String],
    fresh_fingerprint: Option<&str>,
) -> anyhow::Result<Answer>
where
    F: Fn() -> Fut,
    Fut: Future<Output = anyhow::Result<Reached>>,
{
    let login = format!("{}@{}", host.user, host.hostname);
    let mut refused = refused.to_vec();
    let mut retry = false;
    for _ in 0..PASSWORD_ATTEMPTS {
        let prompt = AskRequest {
            login: &login,
            retry,
            new_host_key: fresh_fingerprint,
        };
        let password = match ask.request(prompt).await {
            Ok(password) => password,
            Err(no_answer) => return Ok(Answer::Unanswered(no_answer)),
        };
        retry = true;
        // Sending it once more would just spend another failed login.
        if refused.contains(&password) {
            continue;
        }
        // The asking ends only on a hang-up caused by this answer; one coming from the
        // key attempts before it merely shifts the answers onto fresh connections.
        let first_open = first.is_alive().await;
        match present_credentials(first, spare, dial, host, key, &password).await {
            KeyOffer::Rejected => refused.push(password),
            KeyOffer::Unavailable(e) => return Err(e),
            accepted => {
                secrets::stash(key, &password);
                return Ok(Answer::In(accepted));
            }
        }
        // After too many failed logins OpenSSH hangs up; ssh(1) stops at that point as well.
        if first_open && first.is_closed().await && first.link.hung_up.load(Ordering::SeqCst) {
            break;
        }
    }
    Ok(Answer::Refused)
}

pub(super) fn login_with_password(
    host: &HostEntry,
    handle: Handle<TrustHandler>,
) -> Handle<TrustHandler> {
    tracing::info!(
        host = %host.name,
        "Connected via password authentication — consider setting up SSH key"
    );
    handle
}

/// Outcome of a password that was offered.
pub(super) enum KeyOffer {
    /// Accepted on the first connection.
    Here,
    /// Accepted on a fresh connection.
    There(Handle<TrustHandler>),
    /// The server refused it.
    Rejected,
    /// No verdict: the connection could not be established or it disappeared.
    Unavailable(anyhow::Error),
}

/// Offers `password` as ssh(1) does: through the password method, and through
/// keyboard-interactive, the only one some servers accept (UniFi consoles disable the
/// password method). That part runs on a fresh connection, where the keys tried
/// earlier count against no MaxAuthTries, and it is kept in `spare` for the next
/// answer. The one of the two that a login uses is remembered, so a wrong password
/// costs one failed login instead of two.
pub(super) async fn present_credentials<F, Fut>(
    first: &mut Reached,
    spare: &mut Option<Reached>,
    dial: &F,
    host: &HostEntry,
    key: &str,
    password: &str,
) -> KeyOffer
where
    F: Fn() -> Fut,
    Fut: Future<Output = anyhow::Result<Reached>>,
{
    let method = secrets::login_style(key);
    let mut tried_password = false;
    if method != Some(LoginMethod::KeyboardInteractive) && first.is_alive().await {
        match try_password(&mut first.handle, &host.user, password).await {
            Some(true) => {
                secrets::note_method(key, LoginMethod::Password);
                return KeyOffer::Here;
            }
            Some(false) => tried_password = true,
            // A server that refuses and then hangs up (too many failures) has given its
            // verdict; any other silence is no verdict, and the connection is finished.
            None if first.is_closed().await && first.link.hung_up.load(Ordering::SeqCst) => {
                tried_password = true
            }
            None => first.broken = true,
        }
        if tried_password && method == Some(LoginMethod::Password) {
            return KeyOffer::Rejected;
        }
    }

    let fresh = match spare.take() {
        Some(conn) if !conn.handle.is_closed() => conn,
        _ => match dial().await {
            Ok(conn) => conn,
            Err(e) => return KeyOffer::Unavailable(e),
        },
    };
    // When known_hosts cannot be written, each connection sees the key afresh: this
    // one has to see the same key as the first, whose fingerprint the user was shown.
    if let (Some(seen), Some(now)) = (
        first.link.fresh_fingerprint(),
        fresh.link.fresh_fingerprint(),
    ) && seen != now
    {
        return KeyOffer::Unavailable(
            Declined(format!(
                "SSH login to {} stopped: the host key changed between connections",
                host.name
            ))
            .into(),
        );
    }
    let mut fresh = if method == Some(LoginMethod::Password) {
        fresh
    } else {
        match challenge_login(fresh, &host.user, password).await {
            (Some(conn), ChallengeOutcome::Accepted) => {
                secrets::note_method(key, LoginMethod::KeyboardInteractive);
                return KeyOffer::There(conn.handle);
            }
            (conn, ChallengeOutcome::Refused) => {
                secrets::note_method(key, LoginMethod::KeyboardInteractive);
                *spare = conn;
                return KeyOffer::Rejected;
            }
            // The password method has already rejected this password.
            (_, ChallengeOutcome::Broken) if tried_password => return KeyOffer::Rejected,
            // A second factor is a dead end whichever password is used: report that.
            (_, ChallengeOutcome::WantsCode) => return KeyOffer::Unavailable(
                Declined(format!(
                    "SSH login to {} asks for a verification code, which Vortyx SSH cannot answer",
                    host.name
                ))
                .into(),
            ),
            (Some(conn), ChallengeOutcome::NotOffered) => {
                secrets::note_method(key, LoginMethod::Password);
                conn
            }
            _ => return KeyOffer::Unavailable(anyhow!("SSH login to {} broke off", host.name)),
        }
    };
    if tried_password {
        return KeyOffer::Rejected;
    }
    match try_password(&mut fresh.handle, &host.user, password).await {
        Some(true) => {
            secrets::note_method(key, LoginMethod::Password);
            KeyOffer::There(fresh.handle)
        }
        Some(false) => KeyOffer::Rejected,
        None => KeyOffer::Unavailable(anyhow!("SSH login to {} broke off", host.name)),
    }
}

/// Maximum time a single login request may wait for the verdict of the server.
pub(super) const LOGIN_TIMEOUT: Duration = Duration::from_secs(30);

pub(super) enum KeyVerdict {
    Accepted,
    /// No key was accepted. `encrypted_key` is one that was skipped for lack of its
    /// passphrase, together with whether it is the host's own identity file.
    Rejected {
        encrypted_key: Option<(String, bool)>,
    },
}

/// Tries the agent, then the identity file, then the default keys, in that order.
/// Agent keys that match the host's identity go first, the way ssh(1) orders them; with
/// `IdentitiesOnly` the agent offers nothing more, and the default keys are left out
/// when there is an identity file. `user_started`: a login that the user is watching
/// also retries agent keys that the user declined earlier.
pub(super) async fn sign_in(
    handle: Handle<TrustHandler>,
    host: &HostEntry,
    user_started: bool,
    rsa_sigs: RsaSigPolicy,
    no_method: &Arc<AtomicBool>,
) -> anyhow::Result<(Handle<TrustHandler>, KeyVerdict)> {
    let rsa = RsaDigest::new(rsa_sigs);
    let user = host.user.clone();
    let mut encrypted_key: Option<(String, bool)> = None;

    // 1. Start with the SSH agent — it copes with passphrase-protected keys and is
    //    the commonest auth method for non-interactive clients.
    #[cfg(unix)]
    let (handle, turned_down, mut rsa) = {
        let identities = IdentityQueue {
            keys: entry_identities(host).await,
            only: host.identities_only,
        };
        let (handle, accepted, turned_down, rsa) =
            login_via_agent(handle, &user, user_started, identities, rsa, no_method).await?;
        if accepted {
            return Ok((handle, KeyVerdict::Accepted));
        }
        (handle, turned_down, rsa)
    };
    #[cfg(not(unix))]
    let (turned_down, mut rsa): (Vec<PublicKey>, RsaDigest) = {
        let _ = user_started;
        (Vec::new(), rsa)
    };
    let mut handle = handle;

    // 2. Then the explicit identity_file from the host config. From here on, a key that
    //    the server already declined via the agent is not offered again: each
    //    refusal counts towards its MaxAuthTries.
    if let Some(key_path) = &host.identity_file
        && !declined_earlier(key_path, &turned_down).await
    {
        match try_key_file(&mut handle, &user, key_path, &mut rsa, no_method).await {
            Ok(true) => return Ok((handle, KeyVerdict::Accepted)),
            Ok(false) => {}
            Err(e) => mark_encrypted(&mut encrypted_key, e, true)?,
        }
    }

    // 3. Finally the default key files — this copies the `ssh` binary when no -i flag
    //    is given. Files that do not exist are skipped. A locked one deserves a prompt
    //    only when there is no identity file: ssh(1) would not offer it in that case.
    if host.identities_only && host.identity_file.is_some() {
        return Ok((handle, KeyVerdict::Rejected { encrypted_key }));
    }
    for key_path in stock_key_paths() {
        if key_path.exists() {
            let path_str = key_path.to_string_lossy().into_owned();
            if declined_earlier(&path_str, &turned_down).await {
                continue;
            }
            match try_key_file(&mut handle, &user, &path_str, &mut rsa, no_method).await {
                Ok(true) => return Ok((handle, KeyVerdict::Accepted)),
                Ok(false) => {}
                Err(e) if host.identity_file.is_none() => {
                    mark_encrypted(&mut encrypted_key, e, false)?
                }
                Err(e) => is_hung(e)?,
            }
        }
    }

    Ok((handle, KeyVerdict::Rejected { encrypted_key }))
}

/// Tells whether the key at `primary_file` is one that the server declined via the agent.
/// An RSA key never counts: some agents sign with SHA-1 regardless of the hash requested,
/// and the file key then signs as [`RsaDigest`] dictates.
pub(super) async fn declined_earlier(path: &str, turned_down: &[PublicKey]) -> bool {
    if turned_down.is_empty() {
        return false;
    }
    let path = path.to_string();
    tokio::task::spawn_blocking(move || keyring::read_public_key(&path))
        .await
        .ok()
        .flatten()
        .is_some_and(|key| !key.algorithm().is_rsa() && turned_down.contains(&key))
}
