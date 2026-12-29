//! Management of async SSH sessions through russh.
//!
//! Offers [`RemoteSession`] — a thin wrapper over a russh client handle that
//! supports connecting, running commands, and a graceful disconnect.
//! Order of authentication: SSH agent → identity file → default keys → password
//! (through the password method or keyboard-interactive) → asking the user, if the
//! caller allows it.
//!
//! Hosts that have a `ProxyJump` are reached by way of their bastions: every hop is
//! connected and authenticated one after another, and the following hop travels over a
//! `direct-tcpip` channel opened on the one before (the `ssh -J` model).
//!
//! Timeouts apply to connections and commands:
//! - Connect timeout: 10 seconds (for each hop)
//! - Command timeout: 30 seconds

use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, anyhow};
use russh::ChannelMsg;
use russh::client::Handle;
use tokio::time;

use crate::ssh::entry::HostEntry;

// ---------------------------------------------------------------------------
// Implementation of the russh Handler
// ---------------------------------------------------------------------------

mod agent;
mod credentials;
mod dial;
mod errors;
mod handler;
mod identities;
mod interactive;
use agent::*;
use credentials::*;
pub(crate) use dial::*;
pub use errors::needs_passphrase;
pub(crate) use errors::*;
pub(crate) use handler::*;
use identities::*;
use interactive::*;

/// A russh connection to one host that has been authenticated, together with the
/// jump-host connections used to tunnel it (empty when the connection is direct).
///
/// The bastion handles are owned throughout the connection's whole lifetime, so
/// the chain never outlives anything it carries. Teardown goes in the opposite
/// direction: the session task of the target holds the `direct-tcpip` stream of
/// the hop beneath it, so dropping this struct closes the target first and the
/// closing then cascades outward. It derefs to the [`Handle`] of the target, so
/// callers open channels on it exactly as they did before.
pub(crate) struct LinkChain {
    handle: Handle<TrustHandler>,
    /// Bastions, closest first. Never used directly — ownership keeps them alive.
    _jumps: Vec<Handle<TrustHandler>>,
}

impl std::fmt::Debug for LinkChain {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LinkChain")
            .field("jump_hosts", &self._jumps.len())
            .finish_non_exhaustive()
    }
}

impl std::ops::Deref for LinkChain {
    type Target = Handle<TrustHandler>;

    fn deref(&self) -> &Self::Target {
        &self.handle
    }
}

/// An SSH session, already authenticated, that is ready to execute commands.
///
/// It keeps the russh client handle for as long as it lives.
/// Drop → russh's internal tasks clean up the connection.
///
/// It is wrapped in an Arc so several operations (discovery + metrics) can share it.
#[derive(Clone, Debug)]
pub struct RemoteSession {
    handle: Arc<LinkChain>,
}

impl RemoteSession {
    /// Connects to `host` and authenticates.
    ///
    /// The authentication methods are tried in this order:
    /// 1. SSH agent (unix only, through `SSH_AUTH_SOCK`).
    /// 2. The identity file named in the host config (`identity_file`).
    /// 3. The default key files (`~/.ssh/id_ed25519`, `id_rsa`, and so on).
    /// 4. Password: first the one typed for this login earlier in the session, then
    ///    the one from the host config.
    ///
    /// A host with a `ProxyJump` is reached via its chain of bastions; every hop
    /// authenticates in the same way.
    ///
    /// An error is returned if no method succeeds or the connection times out.
    ///
    /// # Errors
    /// - Connection timeout (> 10 s per hop)
    /// - Authentication failure
    /// - Network failure
    /// - A `ProxyJump` chain that cannot be resolved (a cycle or too many hops)
    pub async fn establish(host: &HostEntry) -> anyhow::Result<Self> {
        Self::open_with(host, PasswordPlan::Remembered).await
    }

    /// [`RemoteSession::connect`], with control over which passwords may be used.
    pub(crate) async fn open_with(
        host: &HostEntry,
        passwords: PasswordPlan<'_>,
    ) -> anyhow::Result<Self> {
        Ok(Self {
            handle: Arc::new(dial_and_login(host, passwords).await?),
        })
    }

    /// Runs a shell command on the remote host and returns its stdout.
    ///
    /// Each call opens a fresh SSH channel, which lets a session be reused
    /// for many commands. The remote exit status is ignored — when it holds
    /// the result, use [`RemoteSession::run_command_checked`].
    ///
    /// # Errors
    /// An error is returned if the channel fails or the command times out (30 s).
    pub async fn run_line(&self, cmd: &str) -> anyhow::Result<String> {
        Ok(self.spawn_exec(cmd).await?.0)
    }

    /// Same as [`RemoteSession::run_command`], except that it returns an error if the
    /// remote command ends with a non-zero status. Meant for `test`-style probes where
    /// the exit code is the answer (e.g. `sudo -n true`).
    ///
    /// # Errors
    /// The same as [`RemoteSession::run_command`], and also a non-zero remote exit status.
    pub async fn run_checked(&self, cmd: &str) -> anyhow::Result<String> {
        let (output, status) = self.spawn_exec(cmd).await?;
        match status {
            // No exit status counts as success — it is worse to fail a command that
            // probably worked than to overlook a rare edge case.
            None | Some(0) => Ok(output),
            Some(code) => Err(anyhow!("remote command exited with status {code}")),
        }
    }

    /// Opens a channel, executes `cmd`, and gives back its stdout and exit status.
    async fn spawn_exec(&self, cmd: &str) -> anyhow::Result<(String, Option<u32>)> {
        let mut channel = self
            .handle
            .channel_open_session()
            .await
            .context("open SSH channel")?;

        channel.exec(true, cmd).await.context("exec SSH command")?;

        time::timeout(Duration::from_secs(30), gather_output(&mut channel))
            .await
            .map_err(|_| anyhow!("command timed out (30 s): {cmd}"))?
            .context("read command output")
    }

    /// Opens a new SSH channel, asks for the SFTP subsystem, and hands back the
    /// channel as an async stream that [`russh_sftp::client::SftpSession::new`] accepts.
    ///
    /// The `RemoteSession` **must** outlive the SFTP session — dropping it closes the
    /// underlying TCP connection.
    ///
    /// # Errors
    /// An error is returned if the channel cannot be opened or if the server
    /// rejects the request for the SFTP subsystem.
    pub async fn open_files_channel(
        &self,
    ) -> anyhow::Result<russh::ChannelStream<russh::client::Msg>> {
        let channel = self
            .handle
            .channel_open_session()
            .await
            .context("open SFTP session channel")?;
        channel
            .request_subsystem(true, "sftp")
            .await
            .context("request SFTP subsystem")?;
        Ok(channel.into_stream())
    }

    /// Closes the SSH connection in a graceful way.
    pub async fn hang_up(self) {
        let _ = self
            .handle
            .disconnect(russh::Disconnect::ByApplication, "", "en")
            .await;
    }
}

pub(super) async fn gather_output(
    channel: &mut russh::Channel<russh::client::Msg>,
) -> anyhow::Result<(String, Option<u32>)> {
    let mut buf = Vec::new();
    let mut exit_status = None;
    loop {
        match channel.wait().await {
            Some(ChannelMsg::Data { ref data }) => {
                buf.extend_from_slice(data);
            }
            Some(ChannelMsg::ExtendedData { .. }) => {
                // stderr — dropped so the parser, which expects stdout only, is not corrupted
            }
            Some(ChannelMsg::ExitStatus { exit_status: code }) => {
                // Store it and keep reading: more stdout can still show up
                // before the channel gets closed.
                exit_status = Some(code);
            }
            Some(ChannelMsg::Eof) => {
                // Keep reading — ExitStatus can come after Eof.
            }
            Some(ChannelMsg::Close) | None => break,
            _ => {}
        }
    }
    // Follow .lines() semantics: turn \r\n into \n to be safe across platforms.
    let raw = String::from_utf8_lossy(&buf);
    let normalised: String = raw.lines().flat_map(|l| [l, "\n"]).collect();
    Ok((normalised, exit_status))
}

#[cfg(test)]
mod tests;
