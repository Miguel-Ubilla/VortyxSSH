//! Candidate key files, the policy for RSA signatures and the ordering of identities.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use anyhow::Context;
use russh::client::{self, Handle};
use russh::keys::{HashAlg, PrivateKeyWithHashAlg, PublicKey};
use tokio::time;

#[cfg(unix)]
use crate::ssh::entry::HostEntry;
use crate::ssh::keyring::{self, KeyLoadError};

// ---------------------------------------------------------------------------
// russh Handler implementation
// ---------------------------------------------------------------------------

use super::*;

/// The hash an RSA key signs with over a single connection: the best one the server
/// lists in `server-sig-algs`, otherwise rsa-sha2-256, accepted by more servers (Dropbear
/// lacks rsa-sha2-512). SHA-1 is used solely for a server that lists nothing else, or is
/// too old to list anything, which is how PuTTY and ssh(1) before 8.8 sign for it. It is
/// asked only once: with a server that lists nothing, every ask would wait a second.
pub(super) struct RsaDigest {
    pub(super) sigs: RsaSigPolicy,
    /// After it is known; `Some(None)` signs using SHA-1.
    pub(super) hash: Option<Option<HashAlg>>,
}

impl RsaDigest {
    pub(super) fn new(sigs: RsaSigPolicy) -> Self {
        // No server-sig-algs is sent by a server too old for rsa-sha2, so there is nothing to wait for.
        let hash = (sigs == RsaSigPolicy::Sha1).then_some(None);
        Self { sigs, hash }
    }

    /// `None` when the key isn't RSA, or when it signs with SHA-1.
    pub(super) async fn pick_for(
        &mut self,
        handle: &Handle<TrustHandler>,
        key: &PublicKey,
    ) -> Option<HashAlg> {
        if !key.algorithm().is_rsa() {
            return None;
        }
        if self.hash.is_none() {
            let listed = time::timeout(LOGIN_TIMEOUT, handle.best_supported_rsa_hash()).await;
            self.hash = Some(match listed.ok().and_then(Result::ok).flatten() {
                Some(Some(hash)) => Some(hash),
                // Only ssh-rsa.
                Some(None) if self.sigs != RsaSigPolicy::Sha2Unlisted => None,
                _ => Some(HashAlg::Sha256),
            });
        }
        self.hash.flatten()
    }
}

/// The information a server's version string gives on RSA key signatures.
#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub(super) enum RsaSigPolicy {
    /// Anything that `server-sig-algs` lists.
    #[default]
    AsListed,
    /// OpenSSH older than 7.2 or Dropbear older than 2020.79: only SHA-1.
    Sha1,
    /// OpenSSH 7.4 lists just ssh-rsa but does accept rsa-sha2, as ssh(1) is aware.
    Sha2Unlisted,
}

pub(super) fn rsa_policy_for(ident: &[u8]) -> RsaSigPolicy {
    let ident = String::from_utf8_lossy(ident);
    let software = ident.splitn(3, '-').nth(2).unwrap_or_default();
    let version = |rest: &str| -> (u32, u32) {
        let mut parts = rest.split(|c: char| !c.is_ascii_digit());
        let major = parts
            .next()
            .and_then(|p| p.parse().ok())
            .unwrap_or(u32::MAX);
        let minor = parts.next().and_then(|p| p.parse().ok()).unwrap_or(0);
        (major, minor)
    };
    if let Some(rest) = software.strip_prefix("OpenSSH_") {
        match version(rest) {
            v if v < (7, 2) => RsaSigPolicy::Sha1,
            (7, 4) => RsaSigPolicy::Sha2Unlisted,
            _ => RsaSigPolicy::AsListed,
        }
    } else if let Some(rest) = software.strip_prefix("dropbear_") {
        if version(rest) < (2020, 79) {
            RsaSigPolicy::Sha1
        } else {
            RsaSigPolicy::AsListed
        }
    } else {
        RsaSigPolicy::AsListed
    }
}

/// The agent keys that a login offers, along with their order.
#[cfg(unix)]
pub(super) struct IdentityQueue {
    /// The keys belonging to the host itself, which are offered first.
    pub(super) keys: Vec<PublicKey>,
    /// `IdentitiesOnly`: no others are offered.
    pub(super) only: bool,
}

#[cfg(unix)]
impl IdentityQueue {
    /// The keys of the agent, in the sequence they are to be offered; the remaining ones keep the agent's.
    pub(super) fn arrange(&self, agent: Vec<PublicKey>) -> Vec<PublicKey> {
        let (mut offers, others): (Vec<_>, Vec<_>) =
            agent.into_iter().partition(|key| self.keys.contains(key));
        if !self.only {
            offers.extend(others);
        }
        offers
    }
}

/// The public keys with which `host` is configured: those of its identity file, or, under
/// `IdentitiesOnly`, those of the default keys, the way ssh(1) takes them. These are file
/// reads, hence kept off the async workers.
#[cfg(unix)]
pub(super) async fn entry_identities(host: &HostEntry) -> Vec<PublicKey> {
    let paths: Vec<String> = match (&host.identity_file, host.identities_only) {
        (Some(path), _) => vec![path.clone()],
        (None, true) => stock_key_paths()
            .iter()
            .map(|path| path.to_string_lossy().into_owned())
            .collect(),
        (None, false) => return Vec::new(),
    };
    tokio::task::spawn_blocking(move || {
        paths
            .iter()
            .filter_map(|path| keyring::read_public_key(path))
            .collect()
    })
    .await
    .unwrap_or_default()
}

/// A key for which the server gave no answer in time: the connection ends up in an
/// unknown state, so the login halts at this point.
#[derive(Debug, thiserror::Error)]
#[error("the SSH server did not answer the login in time")]
pub(super) struct Hung;

pub(super) fn is_hung(err: anyhow::Error) -> anyhow::Result<()> {
    if err.is::<Hung>() {
        return Err(err);
    }
    tracing::debug!(error = %err, "public-key authentication attempt failed");
    Ok(())
}

pub(super) fn mark_encrypted(
    encrypted_key: &mut Option<(String, bool)>,
    err: anyhow::Error,
    identity_file: bool,
) -> anyhow::Result<()> {
    match err.downcast_ref::<KeyLoadError>() {
        Some(KeyLoadError::Encrypted(path)) => {
            if encrypted_key.is_none() {
                *encrypted_key = Some((path.clone(), identity_file));
            }
            Ok(())
        }
        _ => is_hung(err),
    }
}

/// Gives the standard default SSH private key paths, ordered by priority.
/// FIDO (`id_*_sk`) keys are omitted: russh is unable to sign with them, so a
/// locked one would request a passphrase that could never help.
pub(super) fn stock_key_paths() -> Vec<std::path::PathBuf> {
    let Some(home) = dirs::home_dir() else {
        return vec![];
    };
    let ssh = home.join(".ssh");
    ["id_ed25519", "id_rsa", "id_ecdsa"]
        .iter()
        .map(|name| ssh.join(name))
        .collect()
}

pub(super) async fn try_key_file(
    handle: &mut Handle<TrustHandler>,
    user: &str,
    key_path: &str,
    rsa: &mut RsaDigest,
    no_method: &AtomicBool,
) -> anyhow::Result<bool> {
    // load_secret_key is synchronous (file I/O) — hand it to the blocking pool.
    let path = key_path.to_string();
    let key_pair = tokio::task::spawn_blocking(move || keyring::read_key_pair(&path))
        .await
        .context("spawn_blocking panicked")??;
    let hash = rsa.pick_for(handle, key_pair.public_key()).await;

    // russh signs file keys on its own, so abandoning the wait leaves it unaffected.
    let result = time::timeout(
        LOGIN_TIMEOUT,
        handle.authenticate_publickey(user, PrivateKeyWithHashAlg::new(Arc::new(key_pair), hash)),
    )
    .await
    .map_err(|_| Hung)?
    .context("authenticate_publickey")?;
    mark_methods(&result, no_method);
    Ok(result.success())
}

/// Records a login that the server rejected while listing only methods Vortyx SSH lacks
/// (such as gssapi-with-mic): in that case no password or key can get in.
pub(super) fn mark_methods(result: &client::AuthResult, no_method: &AtomicBool) {
    use russh::MethodKind::{KeyboardInteractive, Password, PublicKey};
    if let client::AuthResult::Failure {
        remaining_methods, ..
    } = result
    {
        let usable =
            |m: &russh::MethodKind| matches!(m, PublicKey | Password | KeyboardInteractive);
        if !remaining_methods.is_empty() && !remaining_methods.iter().any(usable) {
            no_method.store(true, Ordering::SeqCst);
        }
    }
}
