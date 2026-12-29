//! Getting to a host: the jump chain, the transport options and the per-hop connect.

use std::borrow::Cow;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{Context, anyhow};
use russh::client::{self, Handle};
use russh::{cipher, compression, kex, mac};
use tokio::sync::watch;
use tokio::time;

use crate::ssh::entry::HostEntry;
use crate::ssh::trust::{self};

// ---------------------------------------------------------------------------
// Implementation of the russh Handler
// ---------------------------------------------------------------------------

use super::*;

/// Time allowance for each hop's TCP connect and SSH handshake.
pub(super) const DIAL_TIMEOUT: Duration = Duration::from_secs(10);

/// Connects to `host`, checks its host key, and authenticates — going through the host's
/// `ProxyJump` chain if it has one. Everything except the terminal passes through here:
/// [`RemoteSession::connect`] (metrics, SFTP, key setup) and tunnels.
///
/// # Errors
/// A connection timeout (> 10 s per hop), a rejected host key, a failed authentication, or
/// a `ProxyJump` chain that cannot be resolved.
pub(crate) async fn dial_and_login(
    host: &HostEntry,
    passwords: PasswordPlan<'_>,
) -> anyhow::Result<LinkChain> {
    dial_chain(host, passwords, false).await
}

/// [`dial_and_login`] for an interactive shell, whose target lends the local agent when
/// `lends_agent` — the caller decides that once, and is also the one that offers it.
/// Bastions never lend it, just like `ssh -J -A`.
pub(crate) async fn dial_for_shell(
    host: &HostEntry,
    passwords: PasswordPlan<'_>,
    lends_agent: bool,
) -> anyhow::Result<LinkChain> {
    dial_chain(host, passwords, lends_agent).await
}

/// Says whether a terminal to `host` lends the local agent. When no agent is running there
/// is nothing to lend, and offering one regardless would give the remote shell an
/// `SSH_AUTH_SOCK` that goes nowhere.
pub(crate) fn lends_agent_to(host: &HostEntry) -> bool {
    host.forward_agent && agent_socket_present()
}

/// Says whether an agent is answering at `SSH_AUTH_SOCK`: the variable survives an agent
/// that has stopped. It is a local connect, so asking costs nothing.
#[cfg(unix)]
pub(super) fn agent_socket_present() -> bool {
    std::env::var_os("SSH_AUTH_SOCK")
        .is_some_and(|path| std::os::unix::net::UnixStream::connect(path).is_ok())
}

/// Authenticating via the agent works on unix only, and so does lending the agent.
#[cfg(not(unix))]
pub(super) fn agent_socket_present() -> bool {
    false
}

/// Both entry points use it, so every native SSH path respects the same keys, agent,
/// passwords, known_hosts policy and bastions.
pub(super) async fn dial_chain(
    host: &HostEntry,
    mut passwords: PasswordPlan<'_>,
    lends_agent: bool,
) -> anyhow::Result<LinkChain> {
    let chain = hop_chain(host).await?;

    // Walk the bastions outward: the first is reached directly, and each later one goes
    // through the one before it. The target then travels over the last hop.
    let mut jumps: Vec<Handle<TrustHandler>> = Vec::with_capacity(chain.len());
    for (i, hop) in chain.iter().enumerate() {
        let key = credential_key(hop, &chain[..i]);
        let handle = match jumps.last() {
            None => dial_plain(hop, &key, &mut passwords, false).await,
            Some(via) => dial_via_hop(via, hop, &key, &mut passwords, false).await,
        }
        .map_err(|e| with_hop(e, format!("ProxyJump via '{}' failed", hop.name)))?;
        jumps.push(handle);
    }

    let key = credential_key(host, &chain);
    let handle = match (jumps.last(), chain.last()) {
        (Some(via), Some(last)) => dial_via_hop(via, host, &key, &mut passwords, lends_agent)
            .await
            .map_err(|e| with_hop(e, format!("connecting via '{}' failed", last.name)))?,
        _ => dial_plain(host, &key, &mut passwords, lends_agent).await?,
    };

    Ok(LinkChain {
        handle,
        _jumps: jumps,
    })
}

/// Wall-clock budget that one [`RemoteSession::connect`] needs for `host`: the per-hop
/// connect timeout and the agent bound, counted for every bastion in its `ProxyJump`
/// chain and once more for the target.
///
/// Callers that wrap the connect in a timeout of their own have to scale it by this — a
/// fixed budget trips on a bastion chain before the connection has had the time that
/// [`dial_and_login`] is entitled to.
pub(crate) async fn dial_budget(host: &HostEntry) -> Duration {
    // A chain that fails to resolve costs nothing to connect; the caller's own attempt will
    // report the reason.
    let hops = hop_chain(host).await.map_or(0, |chain| chain.len());
    // The agent's bound is counted as well, so a working but slow agent is not mistaken for
    // a dead host.
    (DIAL_TIMEOUT + AGENT_ALLOWANCE) * (hops as u32 + 1)
}

// The algorithms on offer, spelled out to match russh 0.46's defaults rather than
// relying on russh's own, whose defaults change between releases: later ones
// remove the SHA-1 MACs that some network gear still requires.

pub(super) const KEX_PREFERENCE: &[kex::Name] = &[
    kex::CURVE25519,
    kex::CURVE25519_PRE_RFC_8731,
    kex::DH_G16_SHA512,
    kex::DH_G14_SHA256,
    // Placed last, so that a server which works without them negotiates as it always did.
    // Some accept nothing else (Cisco RoomOS).
    kex::ECDH_SHA2_NISTP256,
    kex::ECDH_SHA2_NISTP384,
    kex::ECDH_SHA2_NISTP521,
    // The only method without SHA-1 that OpenSSH before 5.7 supports (RHEL 6).
    kex::DH_GEX_SHA256,
    kex::EXTENSION_SUPPORT_AS_CLIENT,
    kex::EXTENSION_SUPPORT_AS_SERVER,
    kex::EXTENSION_OPENSSH_STRICT_KEX_AS_CLIENT,
    kex::EXTENSION_OPENSSH_STRICT_KEX_AS_SERVER,
];

pub(super) const CIPHER_PREFERENCE: &[cipher::Name] = &[
    cipher::CHACHA20_POLY1305,
    cipher::AES_256_GCM,
    // The only one that some servers accept (Cisco RoomOS).
    cipher::AES_128_GCM,
    cipher::AES_256_CTR,
    cipher::AES_192_CTR,
    cipher::AES_128_CTR,
];

pub(super) const MAC_PREFERENCE: &[mac::Name] = &[
    mac::HMAC_SHA512_ETM,
    mac::HMAC_SHA256_ETM,
    mac::HMAC_SHA512,
    mac::HMAC_SHA256,
    mac::HMAC_SHA1_ETM,
    mac::HMAC_SHA1,
];

pub(super) const COMPRESSION_PREFERENCE: &[compression::Name] = &[
    compression::NONE,
    compression::ZLIB,
    compression::ZLIB_LEGACY,
];

/// The russh client configuration for a single hop: algorithms, timeouts, keepalives, and
/// the host key types already saved for it, listed first.
pub(super) fn build_client_config(host: &HostEntry) -> Arc<client::Config> {
    // `client::Config` is `#[non_exhaustive]`: begin with the default and assign fields.
    let mut config = client::Config::default();
    config.preferred = russh::Preferred {
        kex: Cow::Borrowed(KEX_PREFERENCE),
        key: trust::preferred_algorithms(&host.hostname, host.port),
        cipher: Cow::Borrowed(CIPHER_PREFERENCE),
        mac: Cow::Borrowed(MAC_PREFERENCE),
        compression: Cow::Borrowed(COMPRESSION_PREFERENCE),
        ..russh::Preferred::DEFAULT
    };
    // russh requests 8192 bits, whose exponentiations stall the connecting task for up to
    // several seconds; 4096 is the size of group16.
    config.gex = client::GexParams::new(2048, 4096, 8192).expect("valid group sizes");
    // No inactivity timeout: russh does not reset it on the iteration that sends a keepalive,
    // so a peer that never replies to `keepalive@openssh.com` (common in appliance SSH
    // stacks) used to be dropped after 30 s even while its commands were still running.
    // `keepalive_max` still bounds liveness.
    config.keepalive_interval = Some(Duration::from_secs(15));
    config.keepalive_max = 3;
    config.channel_buffer_size = CHANNEL_BACKLOG;
    Arc::new(config)
}

/// Number of messages russh queues for one channel before the whole connection waits for
/// it to be read: effectively unlimited, as in russh 0.46. With russh's 100, a paste echoed
/// back while the terminal waited for window space, or a single tunnel client that stopped
/// reading, froze the connection permanently.
pub(super) const CHANNEL_BACKLOG: usize = 1 << 24;

/// Turns `host`'s `ProxyJump` into the hops that must be connected ahead of it.
///
/// The jump aliases are looked up in the merged host list, so a bastion defined elsewhere
/// in `~/.ssh/config` (or in `hosts.toml`) brings its own HostName/User/Port/IdentityFile.
/// For the usual case without `ProxyJump`, loading is skipped altogether.
///
/// # Errors
/// An unreadable host list, or a chain that cannot be resolved. Both make the connection
/// fail: resolving a bastion alias against nothing would fall back to dialling the alias
/// as a hostname, which is a different machine.
pub(super) async fn hop_chain(host: &HostEntry) -> anyhow::Result<Vec<HostEntry>> {
    if crate::ssh::hops::proxy_jump_value(host).is_none() {
        return Ok(Vec::new());
    }
    // load_all_hosts() does blocking file I/O — keep it away from the async worker.
    let known = tokio::task::spawn_blocking(crate::config::read_merged_inventory)
        .await
        .context("host list load panicked")?
        // Just the outer error: a parse error quotes the offending line of hosts.toml, which
        // could be a saved password.
        .map_err(|e| anyhow!("could not load hosts for ProxyJump resolution: {e}"))?;

    let chain = crate::ssh::hops::expand_chain(host, &known)?;
    tracing::debug!(
        host = %host.name,
        via = %chain.iter().map(|h| h.name.as_str()).collect::<Vec<_>>().join(" -> "),
        "resolved ProxyJump chain"
    );
    Ok(chain)
}

/// Opens a TCP connection to `host`, then authenticates.
pub(super) async fn dial_plain(
    host: &HostEntry,
    key: &str,
    passwords: &mut PasswordPlan<'_>,
    lends_agent: bool,
) -> anyhow::Result<Handle<TrustHandler>> {
    let dial = || open_plain(host, lends_agent);
    conclude_login(dial().await?, host, key, dial, passwords).await
}

/// Reaches `host` via the bastion `via`, which is already connected: a `direct-tcpip`
/// channel on the bastion carries a second SSH session to the target, itself verified and
/// authenticated separately.
pub(super) async fn dial_via_hop(
    via: &Handle<TrustHandler>,
    host: &HostEntry,
    key: &str,
    passwords: &mut PasswordPlan<'_>,
    lends_agent: bool,
) -> anyhow::Result<Handle<TrustHandler>> {
    let dial = || open_via_hop(via, host, lends_agent);
    conclude_login(dial().await?, host, key, dial, passwords).await
}

/// A connection that is past the handshake and the host-key check, but whose
/// authentication is still pending.
pub(super) struct Reached {
    pub(super) handle: Handle<TrustHandler>,
    pub(super) link: LinkProbe,
    /// The session has wound down enough for `link` to tell why it ended.
    pub(super) settled: bool,
    /// A login request got no reply in time; nothing further is sent over it.
    pub(super) broken: bool,
}

impl Reached {
    /// Tells whether a login request can still be sent on this connection.
    pub(super) async fn is_alive(&mut self) -> bool {
        !self.broken && !self.is_closed().await
    }

    /// Tells whether the connection is gone. The first time, it waits (briefly) for the
    /// session to finish, so that the handler has recorded how it ended.
    pub(super) async fn is_closed(&mut self) -> bool {
        if !self.handle.is_closed() {
            return false;
        }
        if !self.settled {
            self.settled = true;
            let _ = time::timeout(Duration::from_secs(1), &mut self.handle).await;
        }
        true
    }
}

/// Opens a TCP connection to `host`, then verifies its host key.
pub(super) async fn open_plain(host: &HostEntry, lends_agent: bool) -> anyhow::Result<Reached> {
    let addr = format!("{}:{}", host.hostname, host.port);
    let (handler, link) = trust_handler(host, lends_agent);
    let handle = time::timeout(
        DIAL_TIMEOUT,
        client::connect(build_client_config(host), addr, handler),
    )
    .await
    .map_err(|_| anyhow!("SSH connection timed out (10 s)"))?
    .map_err(|e| link.explain_connect_error(e))?;
    Ok(Reached {
        handle,
        link,
        settled: false,
        broken: false,
    })
}

/// Opens a `direct-tcpip` channel to `host` on the bastion `via` and performs the SSH
/// handshake across it.
pub(super) async fn open_via_hop(
    via: &Handle<TrustHandler>,
    host: &HostEntry,
    lends_agent: bool,
) -> anyhow::Result<Reached> {
    // The originator address is informational; ssh(1) reports the loopback it forwards from,
    // and servers merely log it.
    //
    // Subject to a timeout like the handshake that follows: the bastion replies only once its
    // own connect() to the target resolves, so a target behind a firewall would otherwise
    // hold the caller for the bastion's entire SYN budget.
    let channel = time::timeout(
        DIAL_TIMEOUT,
        via.channel_open_direct_tcpip(host.hostname.clone(), host.port as u32, "127.0.0.1", 0),
    )
    .await
    .map_err(|_| anyhow!("SSH connection timed out (10 s)"))?
    .with_context(|| format!("open tunnel to {}:{}", host.hostname, host.port))?;

    let (handler, link) = trust_handler(host, lends_agent);
    let handle = time::timeout(
        DIAL_TIMEOUT,
        client::connect_stream(build_client_config(host), channel.into_stream(), handler),
    )
    .await
    .map_err(|_| anyhow!("SSH connection timed out (10 s)"))?
    .map_err(|e| link.explain_connect_error(e))?;
    Ok(Reached {
        handle,
        link,
        settled: false,
        broken: false,
    })
}

/// The host-key verifier for `host`, along with what it will report about the connection.
/// The lookup uses the target's own hostname/port even through a tunnel, so `known_hosts`
/// entries match what an `ssh -J` would record.
pub(super) fn trust_handler(host: &HostEntry, lends_agent: bool) -> (TrustHandler, LinkProbe) {
    let (ended_tx, ended) = watch::channel(());
    let link = LinkProbe {
        hung_up: Arc::new(AtomicBool::new(false)),
        no_method: Arc::new(AtomicBool::new(false)),
        rsa_sigs: Arc::default(),
        fresh_fingerprint: Arc::new(Mutex::new(None)),
        refusal: Arc::new(Mutex::new(None)),
        ended,
    };
    let handler = TrustHandler {
        host: host.hostname.clone(),
        port: host.port,
        hung_up: Arc::clone(&link.hung_up),
        no_method: Arc::clone(&link.no_method),
        rsa_sigs: Arc::clone(&link.rsa_sigs),
        fresh_fingerprint: Arc::clone(&link.fresh_fingerprint),
        refusal: Arc::clone(&link.refusal),
        lends_agent,
        ended: ended_tx,
    };
    (handler, link)
}
