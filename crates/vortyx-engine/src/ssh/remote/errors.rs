//! Login failures with their own types, plus the plan for getting hold of a password.

use std::fmt;

use anyhow::anyhow;

use crate::ssh::entry::HostEntry;
use crate::ssh::secrets::SecretSource;

// ---------------------------------------------------------------------------
// russh Handler implementation (section header)
// ---------------------------------------------------------------------------

/// A connection the server deliberately rejected: either every credential was refused,
/// or its host key no longer agrees with `known_hosts`. It gets its own type so that a
/// caller reconnecting automatically can halt rather than accumulate failed logins.
#[derive(Debug)]
pub(crate) struct Declined(pub(super) String);

impl fmt::Display for Declined {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Declined {}

/// Tells whether `e` is a refused connection, or contains one.
pub(crate) fn was_declined(e: &anyhow::Error) -> bool {
    e.chain().any(|cause| {
        cause.is::<Declined>()
            || matches!(
                cause.downcast_ref::<russh::Error>(),
                Some(russh::Error::UnknownKey)
            )
    })
}

/// Prefixes a hop's error with a note on where it failed. The message is flattened as
/// before, but a refusal or a locked key can still be recognised along the whole
/// jump chain.
pub(super) fn with_hop(e: anyhow::Error, context: String) -> anyhow::Error {
    let message = format!("{context}: {e:#}");
    if let Some(locked) = e.chain().find_map(|c| c.downcast_ref::<NeedsPassphrase>()) {
        NeedsPassphrase {
            path: locked.path.clone(),
            login: locked.login.clone(),
            message,
        }
        .into()
    } else if let Some(login) = password_absent(&e) {
        PasswordAbsent {
            login: login.to_owned(),
            message,
        }
        .into()
    } else if was_declined(&e) {
        Declined(message).into()
    } else {
        anyhow!(message)
    }
}

/// No credential was accepted, and an encrypted key was skipped because its passphrase
/// was missing. It is not final, unlike [`Declined`]: after the key gets unlocked
/// ([`crate::ssh::keyring::unlock`]) the same login may succeed.
#[derive(Debug)]
pub(crate) struct NeedsPassphrase {
    /// Canonical path to the encrypted key.
    pub(super) path: String,
    /// The login key; typing a password for it is just as useful as the passphrase.
    pub(super) login: String,
    pub(super) message: String,
}

impl NeedsPassphrase {
    pub(super) fn new(path: String, login: &str) -> Self {
        // Keep the path at the end: frontends truncate messages at the first ':', which
        // a Windows path contains.
        let message = format!("SSH key requires a passphrase: {path}");
        Self {
            path,
            login: login.to_string(),
            message,
        }
    }
}

impl fmt::Display for NeedsPassphrase {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for NeedsPassphrase {}

/// The encrypted key that a failed connection is waiting for, when that was the cause.
pub fn needs_passphrase(e: &anyhow::Error) -> Option<&str> {
    e.chain()
        .find_map(|cause| cause.downcast_ref::<NeedsPassphrase>())
        .map(|locked| locked.path.as_str())
}

/// No key was accepted and there was no password to attempt. Also not final: when one
/// gets typed for the login elsewhere ([`password::remembered`]) the same
/// connection can be retried.
#[derive(Debug)]
pub(crate) struct PasswordAbsent {
    /// Login key under which the password is remembered.
    pub(super) login: String,
    pub(super) message: String,
}

impl PasswordAbsent {
    pub(super) fn new(login: &str, host_name: &str) -> Self {
        // Avoid ':' — frontends truncate messages there, and the hint has to be preserved.
        let message = format!(
            "SSH authentication failed for {host_name} (no key was accepted and no password is saved; open a terminal to enter it)"
        );
        Self {
            login: login.to_string(),
            message,
        }
    }
}

impl fmt::Display for PasswordAbsent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for PasswordAbsent {}

/// The login that a failed connection needs a password for, when that was the cause.
pub(crate) fn password_absent(e: &anyhow::Error) -> Option<&str> {
    e.chain()
        .find_map(|cause| cause.downcast_ref::<PasswordAbsent>())
        .map(|missing| missing.login.as_str())
}

/// The login key awaited by a connection that halted for lack of a credential:
/// typing a password for it elsewhere lets the connection be retried.
pub(crate) fn pending_login(e: &anyhow::Error) -> Option<&str> {
    e.chain().find_map(|cause| {
        cause
            .downcast_ref::<NeedsPassphrase>()
            .map(|locked| locked.login.as_str())
            .or_else(|| {
                cause
                    .downcast_ref::<PasswordAbsent>()
                    .map(|m| m.login.as_str())
            })
    })
}

/// Determines which login passwords a connection is allowed to use.
pub(crate) enum PasswordPlan<'a> {
    /// The password saved for the host, plus one typed for the login during this session.
    /// For background work: pollers, tunnels that retry, snippets.
    Remembered,
    /// Only keys. Key setup tests a new key in this manner; any password would allow
    /// a broken key to pass.
    KeysOnly,
    /// Same as [`PasswordPlan::Remembered`], and afterwards prompt the user. Meant for a
    /// connection that the user started and is watching.
    Ask(&'a mut dyn SecretSource),
}

/// Number of passwords the user can type for a single login before it fails.
pub(super) const PASSWORD_ATTEMPTS: usize = 3;

/// Key under which a typed password is remembered: the login plus every bastion along
/// the route, so a private address behind a different bastion never receives it.
pub(super) fn credential_key(host: &HostEntry, via: &[HostEntry]) -> String {
    let login = |h: &HostEntry| format!("{}@{}:{}", h.user, h.hostname, h.port);
    std::iter::once(login(host))
        .chain(via.iter().rev().map(login))
        .collect::<Vec<_>>()
        .join(" via ")
}
