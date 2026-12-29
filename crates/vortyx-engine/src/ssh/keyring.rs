//! Loads SSH identity files, passphrase-protected keys included.
//!
//! Passphrases are kept in process memory only — they are never written to disk —
//! and indexed by the canonical path of the private key, so each host that
//! uses the same key unlocks it just once per session.

use std::collections::{HashMap, HashSet};
use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError};

use russh::keys::ssh_key::private::KeypairData;
use russh::keys::{PrivateKey, PublicKey};
use thiserror::Error;
use tokio::sync::{mpsc, watch};

use crate::notices::EngineEvent;

#[derive(Default)]
struct UnlockCache {
    /// Passphrases that successfully decrypted their key.
    passphrases: HashMap<String, String>,
    /// Keys that were found to be encrypted. `unlock_key` accepts no other path, so a
    /// frontend cannot use it to probe arbitrary files.
    encrypted: HashSet<String>,
    /// Keys that a retrying connection has asked about since the last time they were unlocked.
    asked: HashSet<String>,
}

fn passphrases() -> MutexGuard<'static, UnlockCache> {
    static PASSPHRASE_CACHE: OnceLock<Mutex<UnlockCache>> = OnceLock::new();
    PASSPHRASE_CACHE
        .get_or_init(Mutex::default)
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
}

/// Incremented on each unlock, so a connection waiting on a key can proceed again.
fn unlock_beacon() -> &'static watch::Sender<()> {
    static UNLOCK_EPOCH: OnceLock<watch::Sender<()>> = OnceLock::new();
    UNLOCK_EPOCH.get_or_init(|| watch::channel(()).0)
}

/// Error raised when a private key file cannot be loaded or unlocked.
#[derive(Debug, Error)]
pub enum KeyLoadError {
    /// The key is encrypted, and there is no usable cached passphrase.
    #[error("SSH key requires a passphrase: {0}")]
    Encrypted(String),
    /// The passphrase failed to decrypt the key.
    #[error("wrong passphrase")]
    WrongPassphrase,
    /// No connection has requested the passphrase of this key.
    #[error("no passphrase was asked for SSH key {0}")]
    NotRequested(String),
    /// The file could not be read or used, for a reason unrelated to encryption.
    #[error("could not load SSH key {path}: {source}")]
    Load {
        path: String,
        #[source]
        source: anyhow::Error,
    },
}

/// Expands `~/` and, if the file exists, resolves it to a canonical path, so that
/// `~/.ssh/id_ed25519` and `/home/me/.ssh/id_ed25519` use the same cache slot.
pub(crate) fn canonical_key_path(path: &str) -> String {
    let expanded = resolve_home(path);
    std::fs::canonicalize(&expanded)
        .map(|p| strip_verbatim(p.to_string_lossy().into_owned()))
        .unwrap_or(expanded)
}

/// On Windows canonicalization yields `\\?\C:\…`; since the path is displayed to the
/// user, the familiar drive form is kept.
fn strip_verbatim(path: String) -> String {
    match path.strip_prefix(r"\\?\") {
        Some(rest) if rest.get(1..2) == Some(":") => rest.to_string(),
        _ => path,
    }
}

fn resolve_home(path: &str) -> String {
    if (path.starts_with("~/") || path == "~")
        && let Some(home) = dirs::home_dir()
    {
        return path.replacen('~', &home.to_string_lossy(), 1);
    }
    path.to_string()
}

/// Tells whether a passphrase is cached for `primary_file` (a canonical key path, as
/// carried by [`crate::notices::CoreEvent::KeyPassphraseRequired`]).
pub(crate) fn is_key_unlocked(path: &str) -> bool {
    passphrases().passphrases.contains_key(path)
}

/// Requests the passphrase of `primary_file` from the frontends on behalf of
/// `host_name`, for a connection the user initiated. It is skipped if the key got
/// unlocked while that connection was still in progress.
pub async fn request_passphrase(tx: &mpsc::Sender<EngineEvent>, host_name: &str, path: &str) {
    if !is_key_unlocked(path) {
        emit_passphrase_prompt(tx, host_name, path).await;
    }
}

/// [`request_passphrase`] for a connection that retries by itself (a poller, a
/// tunnel): each key is asked for only once until it is unlocked, so a prompt that
/// was dismissed does not reappear on its own.
pub(crate) async fn request_passphrase_once(
    tx: &mpsc::Sender<EngineEvent>,
    host_name: &str,
    path: &str,
) {
    let first = {
        let mut cache = passphrases();
        !cache.passphrases.contains_key(path) && cache.asked.insert(path.to_string())
    };
    if first {
        emit_passphrase_prompt(tx, host_name, path).await;
    }
}

async fn emit_passphrase_prompt(tx: &mpsc::Sender<EngineEvent>, host_name: &str, path: &str) {
    let _ = tx
        .send(EngineEvent::PassphraseNeeded {
            host_name: host_name.to_string(),
            key_path: path.to_string(),
        })
        .await;
}

/// Completes as soon as a passphrase is cached for `primary_file`.
pub(crate) async fn await_unlock(path: &str) {
    // Subscribe ahead of the check, so an unlock happening in between is not lost.
    let mut rx = unlock_beacon().subscribe();
    while !is_key_unlocked(path) {
        // The sender is stored in a static and never gets dropped.
        let _ = rx.changed().await;
    }
}

/// Decrypts `primary_file` using `passphrase` and keeps it for the remainder of the process.
///
/// # Errors
/// [`KeyLoadError::NotRequested`] when no connection found the key to be encrypted,
/// [`KeyLoadError::WrongPassphrase`], or an error for a key that cannot be read or used.
pub fn unlock_key(path: &str, passphrase: &str) -> Result<(), KeyLoadError> {
    let key_path = canonical_key_path(path);
    if !passphrases().encrypted.contains(&key_path) {
        return Err(KeyLoadError::NotRequested(key_path));
    }
    // Try without a passphrase first: it may have been removed on disk after the
    // prompt, in which case the key needs none.
    let loaded = match read_secret_key(&key_path, None) {
        Err(russh::keys::Error::KeyIsEncrypted) => read_secret_key(&key_path, Some(passphrase)),
        plain => plain,
    };
    match loaded {
        Ok(_) => {
            {
                let mut cache = passphrases();
                cache
                    .passphrases
                    .insert(key_path.clone(), passphrase.to_string());
                cache.asked.remove(&key_path);
            }
            unlock_beacon().send_replace(());
            Ok(())
        }
        // Either unreadable, or decrypted into a key that russh cannot sign with (FIDO).
        Err(e @ (russh::keys::Error::IO(_) | russh::keys::Error::UnsupportedKeyType { .. })) => {
            Err(KeyLoadError::Load {
                path: key_path,
                source: e.into(),
            })
        }
        // Since the key is known to be encrypted, any other decode failure is down to the
        // passphrase (russh surfaces it as a cipher or parse error).
        Err(_) => Err(KeyLoadError::WrongPassphrase),
    }
}

/// Public half of the key at `primary_file`, located the way ssh(1) does and never
/// decrypted: the file itself if it is a public key (an `IdentityFile` may point to
/// the `.pub` of a key held only by an agent), otherwise `<path>.pub`, otherwise the
/// plaintext copy that an OpenSSH private key carries, otherwise that of an
/// unencrypted PEM key.
///
/// The comment is left out, so it compares equal to the same key coming from an agent.
pub(crate) fn read_public_key(path: &str) -> Option<PublicKey> {
    let path = resolve_home(path);
    let key = russh::keys::load_public_key(&path)
        .or_else(|_| russh::keys::load_public_key(format!("{path}.pub")))
        .ok()
        .or_else(|| {
            PrivateKey::read_openssh_file(&path)
                .ok()
                .map(|key| key.public_key().clone())
        })
        .or_else(|| Some(read_secret_key(&path, None).ok()?.public_key().clone()))?;
    Some(PublicKey::from(key.key_data().clone()))
}

/// [`russh::keys::load_secret_key`], rejecting a key that russh cannot sign with
/// (FIDO, DSA): signing with one would terminate the whole connection.
fn read_secret_key(path: &str, passphrase: Option<&str>) -> Result<PrivateKey, russh::keys::Error> {
    let key = russh::keys::load_secret_key(path, passphrase)?;
    match key.key_data() {
        KeypairData::Ed25519(_) | KeypairData::Ecdsa(_) | KeypairData::Rsa(_) => Ok(key),
        _ => Err(russh::keys::Error::UnsupportedKeyType {
            key_type_string: key.algorithm().to_string(),
            key_type_raw: Vec::new(),
        }),
    }
}

/// Loads a private key, applying a cached passphrase if the file is encrypted.
///
/// # Errors
/// [`KeyLoadError::Encrypted`] if the key requires a passphrase that is not yet
/// unlocked; [`KeyLoadError::Load`] for I/O or parse failures.
pub(crate) fn read_key_pair(path: &str) -> Result<PrivateKey, KeyLoadError> {
    let key_path = canonical_key_path(path);
    // Try without a passphrase first: a key whose passphrase was removed on disk
    // must not receive a cached one.
    match read_secret_key(&key_path, None) {
        Ok(key) => return Ok(key),
        Err(russh::keys::Error::KeyIsEncrypted) => {}
        Err(e) => {
            return Err(KeyLoadError::Load {
                path: key_path,
                source: e.into(),
            });
        }
    }

    let passphrase = {
        let mut cache = passphrases();
        cache.encrypted.insert(key_path.clone());
        cache.passphrases.get(&key_path).cloned()
    };
    let Some(passphrase) = passphrase else {
        return Err(KeyLoadError::Encrypted(key_path));
    };
    read_secret_key(&key_path, Some(&passphrase)).map_err(|_| {
        // It was re-encrypted after being unlocked: ask once more. Only this passphrase
        // is removed; a newer one unlocked in the meantime is kept.
        let mut cache = passphrases();
        if cache.passphrases.get(&key_path) == Some(&passphrase) {
            cache.passphrases.remove(&key_path);
            cache.asked.remove(&key_path);
        }
        KeyLoadError::Encrypted(key_path)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::{Path, PathBuf};
    use std::process::Command;
    use std::time::Duration;

    fn run_keygen(args: &[&str]) {
        let status = Command::new("ssh-keygen")
            .args(args)
            .status()
            .expect("these tests need ssh-keygen on PATH");
        assert!(status.success(), "ssh-keygen {args:?} failed: {status}");
    }

    fn store_key_file(dir: &Path, passphrase: &str) -> String {
        let path: PathBuf = dir.join("id_ed25519");
        let path = path.to_str().expect("utf-8 path").to_string();
        run_keygen(&["-q", "-t", "ed25519", "-f", &path, "-N", passphrase]);
        path
    }

    #[test]
    fn case_unencrypted_key_loads_without_a_passphrase() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = store_key_file(dir.path(), "");
        read_key_pair(&path).expect("unencrypted key should load");
    }

    #[test]
    fn case_encrypted_key_reports_that_a_passphrase_is_required() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = store_key_file(dir.path(), "correct horse");
        match read_key_pair(&path) {
            Err(KeyLoadError::Encrypted(reported)) => {
                assert_eq!(reported, canonical_key_path(&path))
            }
            other => panic!("expected Encrypted, got {other:?}"),
        }
    }

    #[test]
    fn verifies_unlocking_caches_the_passphrase_for_later_loads() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = store_key_file(dir.path(), "correct horse");
        assert!(read_key_pair(&path).is_err());

        unlock_key(&path, "correct horse").expect("unlock");
        assert!(is_key_unlocked(&canonical_key_path(&path)));
        read_key_pair(&path).expect("cached passphrase should decrypt the key");
    }

    #[test]
    fn case_wrong_passphrase_is_rejected_and_not_cached() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = store_key_file(dir.path(), "correct horse");
        assert!(read_key_pair(&path).is_err());

        assert!(matches!(
            unlock_key(&path, "wrong"),
            Err(KeyLoadError::WrongPassphrase)
        ));
        assert!(matches!(
            read_key_pair(&path),
            Err(KeyLoadError::Encrypted(_))
        ));
    }

    #[test]
    fn case_only_a_key_found_encrypted_can_be_unlocked() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = store_key_file(dir.path(), "correct horse");
        assert!(matches!(
            unlock_key(&path, "correct horse"),
            Err(KeyLoadError::NotRequested(_))
        ));
    }

    #[test]
    fn case_key_changed_on_disk_after_unlocking_is_read_as_it_is_now() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = store_key_file(dir.path(), "correct horse");
        assert!(read_key_pair(&path).is_err());
        unlock_key(&path, "correct horse").expect("unlock");

        run_keygen(&["-q", "-p", "-f", &path, "-P", "correct horse", "-N", "new"]);
        assert!(
            matches!(read_key_pair(&path), Err(KeyLoadError::Encrypted(_))),
            "a stale passphrase must lead to a new prompt"
        );
        assert!(!is_key_unlocked(&canonical_key_path(&path)));

        run_keygen(&["-q", "-p", "-f", &path, "-P", "new", "-N", ""]);
        read_key_pair(&path).expect("a key without a passphrase loads as is");
    }

    #[test]
    fn case_passphrase_removed_on_disk_after_the_prompt_still_unlocks() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = store_key_file(dir.path(), "correct horse");
        assert!(read_key_pair(&path).is_err());

        run_keygen(&["-q", "-p", "-f", &path, "-P", "correct horse", "-N", ""]);
        unlock_key(&path, "correct horse").expect("a plain key needs no passphrase");
        assert!(is_key_unlocked(&canonical_key_path(&path)));
    }

    #[test]
    fn case_windows_verbatim_path_is_shown_in_its_drive_form() {
        let verbatim = String::from(r"\\?\C:\Users\me\.ssh\id_ed25519");
        assert_eq!(strip_verbatim(verbatim), r"C:\Users\me\.ssh\id_ed25519");
        let unc = String::from(r"\\?\UNC\server\share\key");
        assert_eq!(strip_verbatim(unc.clone()), unc);
        assert_eq!(strip_verbatim(String::from("/k/id")), "/k/id");
    }

    #[tokio::test]
    async fn verifies_retrying_connections_ask_once_per_key_and_users_every_time() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = store_key_file(dir.path(), "correct horse");
        assert!(read_key_pair(&path).is_err());
        let key = canonical_key_path(&path);
        let (tx, mut rx) = mpsc::channel(8);
        let mut asked_for = move || {
            std::iter::from_fn(|| rx.try_recv().ok())
                .map(|event| match event {
                    EngineEvent::PassphraseNeeded { host_name, .. } => host_name,
                    other => panic!("unexpected {other:?}"),
                })
                .collect::<Vec<_>>()
        };

        request_passphrase_once(&tx, "poller-a", &key).await;
        request_passphrase_once(&tx, "poller-b", &key).await;
        request_passphrase(&tx, "terminal", &key).await;
        assert_eq!(asked_for(), ["poller-a", "terminal"]);

        unlock_key(&path, "correct horse").expect("unlock");
        request_passphrase(&tx, "terminal", &key).await;
        assert!(asked_for().is_empty(), "an unlocked key is not asked for");

        // Re-encrypted on disk: this deserves a fresh prompt.
        run_keygen(&["-q", "-p", "-f", &path, "-P", "correct horse", "-N", "new"]);
        assert!(read_key_pair(&path).is_err());
        request_passphrase_once(&tx, "poller-a", &key).await;
        request_passphrase_once(&tx, "poller-b", &key).await;
        assert_eq!(asked_for(), ["poller-a"]);
    }

    #[tokio::test]
    async fn case_waiter_wakes_when_its_key_is_unlocked() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = store_key_file(dir.path(), "correct horse");
        assert!(read_key_pair(&path).is_err());
        let key = canonical_key_path(&path);

        let waiter = tokio::spawn(async move { await_unlock(&key).await });
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert!(!waiter.is_finished());

        unlock_key(&path, "correct horse").expect("unlock");
        tokio::time::timeout(Duration::from_secs(5), waiter)
            .await
            .expect("the waiter wakes")
            .expect("the waiter ran");
    }
}
