//! Checks host keys against `known_hosts` the way ssh(1) does.
//!
//! On every platform the keys sit in `~/.ssh/known_hosts`, a file shared with OpenSSH.
//! The Windows build used to store them in `%USERPROFILE%\ssh\known_hosts`
//! (without the dot, which was russh-keys' own choice there); keys pinned in that
//! file are still respected, but nothing is ever written to it again.

use std::borrow::Cow;
use std::path::{Path, PathBuf};

use russh::keys::known_hosts::{known_host_keys_path, learn_known_hosts_path};
use russh::keys::{Algorithm, EcdsaCurve, HashAlg, PublicKey};

/// The conclusion `known_hosts` gives about the key that a server presented.
pub(crate) enum TrustVerdict {
    /// One of the saved keys is a match.
    Known,
    /// The host has no saved key.
    Unknown,
    /// The host has saved keys, and the presented one is not one of them.
    Changed {
        file: PathBuf,
        /// The saved types, in case none of them is that of the presented key.
        pinned: Vec<Algorithm>,
        /// The file is Vortyx SSH's own list, kept apart from the shared `known_hosts`.
        legacy: bool,
    },
    /// The file was unreadable or could not be parsed, or no home exists to locate it.
    Unreadable(PathBuf, russh::keys::Error),
}

/// `~/.ssh/known_hosts`, which is where new keys get saved.
pub(crate) fn primary_file() -> Option<PathBuf> {
    user_home().map(|home| home.join(".ssh").join("known_hosts"))
}

// On Windows `USERPROFILE` comes first, the same way russh-keys resolves its own file.
fn user_home() -> Option<PathBuf> {
    std::env::home_dir()
}

#[cfg(windows)]
fn old_windows_file() -> Option<PathBuf> {
    user_home().map(|home| home.join("ssh").join("known_hosts"))
}

#[cfg(not(windows))]
fn old_windows_file() -> Option<PathBuf> {
    None
}

/// The files to look at, in the order given.
fn lookup_files() -> Vec<PathBuf> {
    primary_file()
        .into_iter()
        .chain(old_windows_file())
        .collect()
}

/// Compares `key`, presented by `host:port`, with the saved keys.
pub(crate) fn verify_host_key(host: &str, port: u16, key: &PublicKey) -> TrustVerdict {
    verify_in(&lookup_files(), host, port, key)
}

/// Whichever file is first to hold a key for the host makes the decision. One
/// matching line suffices, as in ssh(1): an outdated line beside the right one
/// rejects nothing. A key whose type nobody saved is rejected as well, like ssh(1)
/// does: otherwise a server presenting only another type, as a man in the middle
/// can, would be taken for a new host. A file that cannot be opened is treated as
/// empty, as in ssh(1).
fn verify_in(files: &[PathBuf], host: &str, port: u16, key: &PublicKey) -> TrustVerdict {
    // Without a home there is nothing to compare against, and no place to pin a key.
    if files.is_empty() {
        return TrustVerdict::Unreadable(
            PathBuf::from("~/.ssh/known_hosts"),
            russh::keys::Error::NoHomeDir,
        );
    }
    for file in files {
        let saved = match pinned_keys(file, host, port) {
            Ok(saved) => saved,
            Err(e) => return TrustVerdict::Unreadable(file.clone(), e),
        };
        if saved.iter().any(|k| k.key_data() == key.key_data()) {
            return TrustVerdict::Known;
        }
        if !saved.is_empty() {
            let mut pinned = Vec::new();
            if !saved.iter().any(|k| same_algorithm(k, key)) {
                for algorithm in saved.iter().map(PublicKey::algorithm) {
                    if !pinned.contains(&algorithm) {
                        pinned.push(algorithm);
                    }
                }
            }
            return TrustVerdict::Changed {
                file: file.clone(),
                pinned,
                legacy: old_windows_file().as_ref() == Some(file),
            };
        }
    }
    TrustVerdict::Unknown
}

/// The keys that `file` contains for `host:port`. ssh(1) writes names in lower case
/// and matches them ignoring case, so a mixed-case name is searched in both forms.
fn pinned_keys(file: &Path, host: &str, port: u16) -> Result<Vec<PublicKey>, russh::keys::Error> {
    let lower = host.to_ascii_lowercase();
    let mut names = vec![host];
    if lower != host {
        names.push(&lower);
    }
    let mut keys = Vec::new();
    for name in names {
        keys.extend(
            known_host_keys_path(name, port, file)?
                .into_iter()
                .map(|(_, key)| key),
        );
    }
    Ok(keys)
}

/// Stores a key seen for the first time on this connection (trust on first use).
pub(crate) fn remember_host_key(
    host: &str,
    port: u16,
    key: &PublicKey,
) -> Result<(), russh::keys::Error> {
    let path = primary_file().ok_or(russh::keys::Error::NoHomeDir)?;
    learn_known_hosts_path(host, port, key, path)
}

/// Host key algorithms requested when nothing is pinned: the russh 0.46 list,
/// which Vortyx SSH was shipped with, followed by P-384, placed last so that no server
/// that already worked presents a different key; some devices have no other
/// (Cisco RoomOS set to ECDSA). `ssh-rsa` (SHA-1) goes only after all of those, for
/// servers older than OpenSSH 7.2 that offer nothing else (RHEL 6).
const ALGORITHM_ORDER: &[Algorithm] = &[
    Algorithm::Ed25519,
    Algorithm::Ecdsa {
        curve: EcdsaCurve::NistP256,
    },
    Algorithm::Ecdsa {
        curve: EcdsaCurve::NistP521,
    },
    Algorithm::Rsa {
        hash: Some(HashAlg::Sha256),
    },
    Algorithm::Rsa {
        hash: Some(HashAlg::Sha512),
    },
    Algorithm::Ecdsa {
        curve: EcdsaCurve::NistP384,
    },
    Algorithm::Rsa { hash: None },
];

/// Host key algorithms for `host:port`, with those of the keys saved for it in front,
/// ordered like ssh(1) does: a server holding several keys then presents the pinned
/// one, instead of one of another type that would be mistaken for new.
pub(crate) fn preferred_algorithms(host: &str, port: u16) -> Cow<'static, [Algorithm]> {
    preferred_algorithms_in(&lookup_files(), host, port)
}

fn preferred_algorithms_in(files: &[PathBuf], host: &str, port: u16) -> Cow<'static, [Algorithm]> {
    let Some(saved) = files
        .iter()
        .filter_map(|file| pinned_keys(file, host, port).ok())
        .find(|saved| !saved.is_empty())
    else {
        return Cow::Borrowed(ALGORITHM_ORDER);
    };
    let (mut order, rest): (Vec<Algorithm>, Vec<Algorithm>) = ALGORITHM_ORDER
        .iter()
        .cloned()
        // A saved RSA key pulls ssh-rsa in with it, behind both SHA-2 forms: an
        // OpenSSH older than 7.2 presents that key in no other way.
        .partition(|algo| saved.iter().any(|k| matches_algorithm(k, algo)));
    order.extend(rest);
    Cow::Owned(order)
}

/// Types are compared per key: an RSA key is a single type, whichever hash it signs with.
fn same_algorithm(a: &PublicKey, b: &PublicKey) -> bool {
    a.algorithm() == b.algorithm()
}

fn matches_algorithm(key: &PublicKey, algo: &Algorithm) -> bool {
    match algo {
        Algorithm::Rsa { .. } => key.algorithm().is_rsa(),
        _ => key.algorithm() == *algo,
    }
}

/// The host, named the way a rejection message names it.
fn label_for(host: &str, port: u16) -> String {
    if port == 22 {
        host.to_string()
    } else {
        format!("{host} port {port}")
    }
}

/// The key type named as `ssh-keygen -l` does, curve included, because a server can
/// switch curves, plus the name OpenSSH gives to the server's file for it.
fn algorithm_label(algorithm: &Algorithm) -> (String, Option<&'static str>) {
    match algorithm {
        Algorithm::Ed25519 => ("ED25519".into(), Some("ed25519")),
        Algorithm::Ecdsa { curve } => {
            let bits = match curve {
                EcdsaCurve::NistP256 => 256,
                EcdsaCurve::NistP384 => 384,
                EcdsaCurve::NistP521 => 521,
            };
            (format!("ECDSA P-{bits}"), Some("ecdsa"))
        }
        Algorithm::Rsa { .. } => ("RSA".into(), Some("rsa")),
        other => (other.to_string(), None),
    }
}

/// Displayed when a saved key does not match anymore. The first ':' ends the headline,
/// so a frontend that truncates there retains only that.
///
/// It names the type of the presented key: a server has one key per type, and checking
/// the key of another type on the server reveals a mismatch that does not exist. A
/// rejection coming from the legacy file states that it is Vortyx SSH's own list, or a
/// user whose PuTTY and `ssh` connect fine has no reason to believe it.
pub(crate) fn mismatch_notice(
    host: &str,
    port: u16,
    key: &PublicKey,
    file: &Path,
    pinned: &[Algorithm],
    legacy: bool,
) -> String {
    // Away from port 22, `ssh-keygen -R` expects `[host]:port`; it is quoted, otherwise
    // zsh treats it as a glob.
    let target = if port == 22 {
        host.to_string()
    } else {
        format!("[{host}]:{port}")
    };
    let (kind, server_file) = algorithm_label(&key.algorithm());
    let saved = if pinned.is_empty() {
        "the one".to_string()
    } else {
        let types: Vec<String> = pinned.iter().map(|a| algorithm_label(a).0).collect();
        format!("the {} key", types.join(" or "))
    };
    let whose = if legacy {
        ", the list Vortyx SSH keeps for itself, which PuTTY and OpenSSH never read"
    } else {
        ""
    };
    let how = server_file
        .map(|name| format!(", e.g. with ssh-keygen -lf /etc/ssh/ssh_host_{name}_key.pub"))
        .unwrap_or_default();
    format!(
        "Host key of {who} has changed: its {kind} key {fingerprint} does not match \
         {saved} saved in {file}{whose}. If the server was reinstalled or replaced, \
         check that key on the server{how}, then remove the old one with \
         ssh-keygen -R \"{target}\" -f \"{file}\". \
         Otherwise someone may be intercepting the connection.",
        who = label_for(host, port),
        fingerprint = key.fingerprint(HashAlg::Sha256),
        file = file.display(),
    )
}

/// Displayed when a `known_hosts` file is unusable: the connection is rejected
/// instead of admitting a key that was not checked.
pub(crate) fn corrupt_notice(
    host: &str,
    port: u16,
    file: &Path,
    error: &russh::keys::Error,
) -> String {
    format!(
        "Host key of {} could not be checked: {} is unreadable ({error})",
        label_for(host, port),
        file.display()
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use russh::keys::PrivateKey;
    use russh::keys::ssh_key::private::RsaKeypair;
    use std::io::Write;

    fn ed25519() -> PublicKey {
        let mut rng = russh::keys::key::safe_rng();
        PrivateKey::random(&mut rng, Algorithm::Ed25519)
            .expect("ed25519 key")
            .public_key()
            .clone()
    }

    fn write(file: &Path, lines: &[String]) {
        let mut f = std::fs::File::create(file).expect("create");
        for line in lines {
            writeln!(f, "{line}").expect("write");
        }
    }

    fn line(host: &str, key: &PublicKey) -> String {
        format!("{host} {}", key.to_openssh().expect("openssh line"))
    }

    #[test]
    fn case_saved_key_is_known_and_a_different_one_changed() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("known_hosts");
        let (server, other) = (ed25519(), ed25519());
        write(&file, &[line("10.0.0.5", &server)]);
        let files = [file.clone()];

        assert!(matches!(
            verify_in(&files, "10.0.0.5", 22, &server),
            TrustVerdict::Known
        ));
        match verify_in(&files, "10.0.0.5", 22, &other) {
            TrustVerdict::Changed {
                file: path,
                pinned,
                legacy,
            } => {
                assert_eq!(path, file);
                // Identical type: there is nothing to name.
                assert!(pinned.is_empty());
                assert!(!legacy);
            }
            _ => panic!("expected a changed key"),
        }
        assert!(matches!(
            verify_in(&files, "10.0.0.6", 22, &other),
            TrustVerdict::Unknown
        ));
    }

    #[test]
    fn case_stale_line_next_to_the_right_one_is_no_refusal() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("known_hosts");
        let (old, new) = (ed25519(), ed25519());
        write(&file, &[line("vm", &old), line("vm", &new)]);
        assert!(matches!(
            verify_in(&[file], "vm", 22, &new),
            TrustVerdict::Known
        ));
    }

    #[test]
    fn case_first_file_with_a_key_for_the_host_decides() {
        let dir = tempfile::tempdir().unwrap();
        let (primary, legacy) = (dir.path().join("a"), dir.path().join("b"));
        let (server, stale) = (ed25519(), ed25519());
        let files = [primary.clone(), legacy.clone()];

        // The legacy pin keeps rejecting a key that nobody saved elsewhere...
        write(&legacy, &[line("vm", &stale)]);
        match verify_in(&files, "vm", 22, &server) {
            TrustVerdict::Changed { file, .. } => assert_eq!(file, legacy),
            _ => panic!("expected the legacy pin to refuse"),
        }
        // ...until the key gets saved in the primary file, the one read first.
        write(&primary, &[line("vm", &server)]);
        assert!(matches!(
            verify_in(&files, "vm", 22, &server),
            TrustVerdict::Known
        ));
        // The legacy file never overrules an outdated primary pin.
        write(&primary, &[line("vm", &stale)]);
        write(&legacy, &[line("vm", &server)]);
        match verify_in(&files, "vm", 22, &server) {
            TrustVerdict::Changed { file, .. } => assert_eq!(file, primary),
            _ => panic!("expected the primary pin to refuse"),
        }
    }

    #[test]
    fn case_key_of_a_type_nobody_saved_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("known_hosts");
        write(&file, &[line("vm", &ed25519())]);
        // This is what a man in the middle presents when it lacks an Ed25519 key.
        let p384 = russh::keys::parse_public_key_base64(
            "AAAAE2VjZHNhLXNoYTItbmlzdHAzODQAAAAIbmlzdHAzODQAAABhBPsWebQPfTKmztyvWSqgE1HXWtAJwl6Y\
             YUx43JswHMefMvUBiOAnCS20o697vnbFr6WtNWGsTt48NyDfBtwezmZ4wyhOqDnd7kJL8MUsWd3S7E4xe5RBd\
             U39kfoUDZ2WOQ==",
        )
        .expect("p384 key");
        match verify_in(std::slice::from_ref(&file), "vm", 22, &p384) {
            TrustVerdict::Changed {
                file: path, pinned, ..
            } => {
                assert_eq!(path, file);
                assert_eq!(pinned, [Algorithm::Ed25519]);
            }
            _ => panic!("a key of another type passed for a new host"),
        }
        // A host that has nothing saved still trusts the first key it sees.
        assert!(matches!(
            verify_in(&[file], "other", 22, &p384),
            TrustVerdict::Unknown
        ));
    }

    #[test]
    fn case_no_home_refuses_rather_than_trust_anything() {
        assert!(matches!(
            verify_in(&[], "vm", 22, &ed25519()),
            TrustVerdict::Unreadable(..)
        ));
    }

    #[test]
    fn case_mixed_case_name_finds_the_pin_ssh_wrote_in_lower_case() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("known_hosts");
        let (server, other) = (ed25519(), ed25519());
        write(&file, &[line("build.corp.lan", &server)]);
        let files = [file];
        assert!(matches!(
            verify_in(&files, "Build.Corp.lan", 22, &server),
            TrustVerdict::Known
        ));
        assert!(matches!(
            verify_in(&files, "Build.Corp.lan", 22, &other),
            TrustVerdict::Changed { .. }
        ));
    }

    #[test]
    fn verifies_saved_types_are_preferred() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("known_hosts");
        write(&file, &[]);
        let files = [file.clone()];
        assert_eq!(preferred_algorithms_in(&files, "vm", 22), ALGORITHM_ORDER);

        // Before 8.5, ssh(1) pinned ECDSA, which must therefore precede Ed25519.
        let ecdsa = russh::keys::parse_public_key_base64(
            "AAAAE2VjZHNhLXNoYTItbmlzdHAyNTYAAAAIbmlzdHAyNTYAAABBBAdX7uLfmKNNWdDCmvSEIf+RcVQX7pM+\
             X+JsRGPG88ZBnYMJCOypWfiNliHIPyo8fNivzpE4a6ZynYc8KHiEz+4=",
        )
        .expect("ecdsa key");
        write(&file, &[line("vm", &ecdsa)]);
        let order = preferred_algorithms_in(&files, "vm", 22);
        let p256 = Algorithm::Ecdsa {
            curve: EcdsaCurve::NistP256,
        };
        assert_eq!(order.first(), Some(&p256));
        assert_eq!(order.len(), ALGORITHM_ORDER.len());
    }

    #[test]
    fn case_p384_pin_is_asked_for() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("known_hosts");
        let p384 = russh::keys::parse_public_key_base64(
            "AAAAE2VjZHNhLXNoYTItbmlzdHAzODQAAAAIbmlzdHAzODQAAABhBPsWebQPfTKmztyvWSqgE1HXWtAJwl6Y\
             YUx43JswHMefMvUBiOAnCS20o697vnbFr6WtNWGsTt48NyDfBtwezmZ4wyhOqDnd7kJL8MUsWd3S7E4xe5RBd\
             U39kfoUDZ2WOQ==",
        )
        .expect("p384 key");
        write(&file, &[line("vm", &p384)]);
        let order = preferred_algorithms_in(&[file], "vm", 22);
        let p384 = Algorithm::Ecdsa {
            curve: EcdsaCurve::NistP384,
        };
        assert_eq!(order.first(), Some(&p384));
        assert_eq!(order.len(), ALGORITHM_ORDER.len());
    }

    #[test]
    fn verifies_nothing_pinned_asks_for_p384_then_sha1_last() {
        let p384 = Algorithm::Ecdsa {
            curve: EcdsaCurve::NistP384,
        };
        assert_eq!(
            ALGORITHM_ORDER[ALGORITHM_ORDER.len() - 2..],
            [p384, Algorithm::Rsa { hash: None }]
        );
    }

    #[test]
    fn case_rsa_pin_asks_for_sha2_then_sha1() {
        let mut rng = russh::keys::key::safe_rng();
        let pair = RsaKeypair::random(&mut rng, 2048).expect("rsa key");
        let pinned = PrivateKey::from(pair).public_key().clone();
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("known_hosts");
        write(&file, &[line("vm", &pinned)]);
        let order = preferred_algorithms_in(&[file], "vm", 22);
        assert_eq!(
            order[..3],
            [
                Algorithm::Rsa {
                    hash: Some(HashAlg::Sha256)
                },
                Algorithm::Rsa {
                    hash: Some(HashAlg::Sha512)
                },
                Algorithm::Rsa { hash: None },
            ]
        );
        assert_eq!(order[3], Algorithm::Ed25519);
    }

    #[test]
    fn case_rsa_pin_holds_whatever_hash_was_negotiated() {
        let rsa = || {
            let mut rng = russh::keys::key::safe_rng();
            let pair = RsaKeypair::random(&mut rng, 2048).expect("rsa key");
            PrivateKey::from(pair).public_key().clone()
        };
        let pinned = rsa();
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("known_hosts");
        write(&file, &[line("vm", &pinned)]);
        let files = [file.clone()];
        assert!(matches!(
            verify_in(&files, "vm", 22, &pinned),
            TrustVerdict::Known
        ));
        // A different RSA key counts as changed, not as a new type to be trusted.
        match verify_in(&files, "vm", 22, &rsa()) {
            TrustVerdict::Changed {
                file: path, pinned, ..
            } => assert_eq!((path, pinned), (file, vec![])),
            _ => panic!("an RSA key under another hash name slipped past the pin"),
        }
    }

    #[test]
    fn case_refusal_names_the_key_the_file_and_the_remedy() {
        let file = Path::new("/home/me/.ssh/known_hosts");
        let key = ed25519();
        let message = mismatch_notice("10.0.0.5", 2222, &key, file, &[], false);
        // A frontend that truncates at the first ':' retains the headline.
        assert_eq!(
            message.split(':').next(),
            Some("Host key of 10.0.0.5 port 2222 has changed")
        );
        let fingerprint = key.fingerprint(HashAlg::Sha256).to_string();
        assert!(message.contains(&format!(
            "its ED25519 key {fingerprint} does not match the one saved in /home/me/.ssh/known_hosts."
        )));
        assert!(message.contains("ssh-keygen -lf /etc/ssh/ssh_host_ed25519_key.pub"));
        assert!(
            message.contains("ssh-keygen -R \"[10.0.0.5]:2222\" -f \"/home/me/.ssh/known_hosts\"")
        );
        assert!(!message.contains("PuTTY"));
    }

    #[test]
    fn case_refusal_names_the_saved_type_when_another_is_offered() {
        let file = Path::new("/home/me/.ssh/known_hosts");
        let p256 = Algorithm::Ecdsa {
            curve: EcdsaCurve::NistP256,
        };
        let message = mismatch_notice(
            "vm",
            22,
            &ed25519(),
            file,
            std::slice::from_ref(&p256),
            false,
        );
        assert!(
            message
                .contains("does not match the ECDSA P-256 key saved in /home/me/.ssh/known_hosts.")
        );
        let rsa = Algorithm::Rsa { hash: None };
        let message = mismatch_notice("vm", 22, &ed25519(), file, &[p256, rsa], false);
        assert!(message.contains("does not match the ECDSA P-256 or RSA key saved in"));
    }

    #[test]
    fn a_legacy_refusal_says_the_file_belongs_to_the_app() {
        let file = Path::new(r"C:\Users\me\ssh\known_hosts");
        let message = mismatch_notice("192.168.1.25", 22, &ed25519(), file, &[], true);
        assert_eq!(
            message.split(':').next(),
            Some("Host key of 192.168.1.25 has changed")
        );
        assert!(message.contains(
            r"saved in C:\Users\me\ssh\known_hosts, the list Vortyx SSH keeps for itself, which PuTTY and OpenSSH never read."
        ));
        assert!(
            message.contains(r#"ssh-keygen -R "192.168.1.25" -f "C:\Users\me\ssh\known_hosts""#)
        );
    }

    /// The old file, in which russh-keys pinned keys on Windows, continues to be read.
    #[cfg(windows)]
    #[test]
    fn case_legacy_file_is_still_read() {
        let home = tempfile::tempdir().unwrap();
        // SAFETY: isolated test verifying Windows legacy known_hosts resolution.
        unsafe {
            std::env::set_var("USERPROFILE", home.path());
        }
        let key = ed25519();
        let legacy = old_windows_file().expect("legacy path");
        assert_eq!(legacy, home.path().join("ssh").join("known_hosts"));
        std::fs::create_dir_all(legacy.parent().unwrap()).unwrap();
        write(&legacy, &[line("vm", &key)]);
        assert_eq!(
            primary_file(),
            Some(home.path().join(".ssh").join("known_hosts"))
        );
        assert!(matches!(
            verify_host_key("vm", 22, &key),
            TrustVerdict::Known
        ));
        // A rejection coming from it states that it is the old file.
        assert!(matches!(
            verify_host_key("vm", 22, &ed25519()),
            TrustVerdict::Changed { legacy: true, .. }
        ));
    }
}
