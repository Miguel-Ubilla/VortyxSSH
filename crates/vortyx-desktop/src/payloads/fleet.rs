//! Hosts, port-forward rules, and the form used to edit them.

use serde::{Deserialize, Serialize};

use vortyx_engine::ssh::entry::{EntryOrigin, HostEntry, WatchMode};
use vortyx_engine::ssh::forwarding::{ForwardState, PortForward};

/// Where a host comes from; mirrors `vortyx_engine::ssh::entry::HostSource`.
#[derive(Debug, Clone, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub enum OriginPayload {
    SshConfig,
    Manual,
}

/// The way a host is monitored; mirrors `vortyx_engine::ssh::entry::MonitorMode`.
/// `tcpPort` means only reachability — no login, no metrics.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub enum WatchModePayload {
    Ssh,
    TcpPort,
}

impl From<WatchMode> for WatchModePayload {
    fn from(mode: WatchMode) -> Self {
        match mode {
            WatchMode::Ssh => Self::Ssh,
            WatchMode::TcpPort => Self::TcpPort,
        }
    }
}

impl From<WatchModePayload> for WatchMode {
    fn from(mode: WatchModePayload) -> Self {
        match mode {
            WatchModePayload::Ssh => Self::Ssh,
            WatchModePayload::TcpPort => Self::TcpPort,
        }
    }
}

/// A host as the frontend sees it — with password and private-key material left out.
/// `hasKey` says whether an identity file is configured;
/// the key path never crosses the boundary itself.
#[derive(Debug, Clone, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct HostPayload {
    pub name: String,
    pub hostname: String,
    pub user: String,
    pub port: u16,
    pub tags: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub notes: Option<String>,
    /// Picture for the card, as a `data:image/png;base64,…` URI; initials when absent.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    pub source: OriginPayload,
    pub has_key: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub password_auth_disabled: Option<bool>,
    pub monitoring: WatchModePayload,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub monitor_port: Option<u16>,
    pub local_forwards: Vec<ForwardRulePayload>,
    pub tunnel_autostart: bool,
    pub forward_agent: bool,
}

/// A single `ssh -L` rule: listen here on `bindAddress:bindPort` and
/// reach `remoteHost:remotePort` as the host resolves it. Without a `bindAddress` the
/// loopback is used, as with ssh.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct ForwardRulePayload {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bind_address: Option<String>,
    pub bind_port: u16,
    pub remote_host: String,
    pub remote_port: u16,
}

/// The current standing of a host's tunnel. Tagged internally on `service_kind`,
/// the same as `LinkStatePayload`.
#[derive(Debug, Clone, Serialize, Deserialize, specta::Type)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum ForwardStatePayload {
    Connecting,
    Up,
    Retrying { message: String },
    Failed { message: String },
    Stopped,
}

/// Host form payload received by `upsert_host_entry`. It always
/// yields a **manual** `HostEntry`: editing an SSH-config import saves a copy that shadows
/// the import, while `~/.ssh/config` itself is never written.
/// `password`/`identityFile` come in here (the create/edit form owns them) but never
/// leave again: the outbound `HostPayload` omits both. Because it is inbound only, it
/// derives only `Deserialize` (not `Serialize`).
#[derive(Debug, Clone, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct HostDraftPayload {
    pub name: String,
    pub hostname: String,
    pub user: String,
    pub port: u16,
    #[serde(default)]
    pub identity_file: Option<String>,
    #[serde(default)]
    pub password: Option<String>,
    #[serde(default)]
    pub proxy_jump: Option<String>,
    // On the wire `tags[]` is mandatory; the form always sends an
    // array, hence no `serde(default)` — that would emit an optional `tags?` and drift.
    pub tags: Vec<String>,
    #[serde(default)]
    pub notes: Option<String>,
    /// Unlike a secret, the icon is visible to the form, so what arrives is what is kept:
    /// `None` removes it.
    #[serde(default)]
    pub icon: Option<String>,
    #[serde(default)]
    pub monitoring: Option<WatchModePayload>,
    #[serde(default)]
    pub monitor_port: Option<u16>,
    pub local_forwards: Vec<ForwardRulePayload>,
    pub tunnel_autostart: bool,
    pub forward_agent: bool,
}

impl From<&EntryOrigin> for OriginPayload {
    fn from(source: &EntryOrigin) -> Self {
        match source {
            EntryOrigin::SshConfig => Self::SshConfig,
            EntryOrigin::Manual => Self::Manual,
        }
    }
}

impl From<&HostEntry> for HostPayload {
    fn from(host: &HostEntry) -> Self {
        Self {
            name: host.name.clone(),
            hostname: host.hostname.clone(),
            user: host.user.clone(),
            port: host.port,
            tags: host.tags.clone(),
            notes: host.notes.clone(),
            icon: host.icon.clone(),
            source: (&host.source).into(),
            has_key: host.identity_file.is_some(),
            password_auth_disabled: host.password_auth_disabled,
            monitoring: host.monitoring.into(),
            monitor_port: host.monitor_port,
            local_forwards: host.local_forwards.iter().map(Into::into).collect(),
            tunnel_autostart: host.tunnel_autostart,
            forward_agent: host.forward_agent,
        }
    }
}

impl From<&PortForward> for ForwardRulePayload {
    fn from(forward: &PortForward) -> Self {
        Self {
            bind_address: forward.bind_address.clone(),
            bind_port: forward.bind_port,
            remote_host: forward.remote_host.clone(),
            remote_port: forward.remote_port,
        }
    }
}

impl From<ForwardRulePayload> for PortForward {
    fn from(payload: ForwardRulePayload) -> Self {
        Self {
            bind_address: payload.bind_address,
            bind_port: payload.bind_port,
            remote_host: payload.remote_host,
            remote_port: payload.remote_port,
        }
    }
}

const ICON_PREFIX: &str = "data:image/png;base64,";
/// Upper bound for the stored URI. A 128×128 PNG comes well under this; anything bigger
/// would swell `hosts.toml`, which is rewritten on every save.
const ICON_MAX_LEN: usize = 120_000;

/// Refuses an icon that is not a PNG data URI of a sensible size. The form always scales the
/// picture and re-encodes it as PNG, so anything else did not come from it.
pub fn validate_icon(icon: Option<&str>) -> Result<(), String> {
    let Some(icon) = icon.filter(|i| !i.is_empty()) else {
        return Ok(());
    };
    let body = icon
        .strip_prefix(ICON_PREFIX)
        .ok_or("the icon must be a PNG image")?;
    if icon.len() > ICON_MAX_LEN {
        return Err("the icon image is too large".to_string());
    }
    if body.is_empty()
        || !body
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'='))
    {
        return Err("the icon image is not valid".to_string());
    }
    Ok(())
}

/// Refuses a rule that `hosts.toml` would be unable to read back. Rules are kept in the `ssh -L`
/// notation, so one that fails to survive it — a zero port, an empty host — would get
/// saved, then discarded with a warning at the next load.
pub fn validate_rules(forwards: &[ForwardRulePayload]) -> Result<(), String> {
    for payload in forwards {
        let forward = PortForward::from(payload.clone());
        if forward.to_string().parse::<PortForward>().as_ref() != Ok(&forward) {
            return Err(format!("'{forward}' is not a valid port forward"));
        }
    }
    Ok(())
}

impl From<&ForwardState> for ForwardStatePayload {
    fn from(status: &ForwardState) -> Self {
        match status {
            ForwardState::Connecting => Self::Connecting,
            ForwardState::Up => Self::Up,
            ForwardState::Retrying(message) => Self::Retrying {
                message: message.clone(),
            },
            ForwardState::Failed(message) => Self::Failed {
                message: message.clone(),
            },
            ForwardState::Stopped => Self::Stopped,
        }
    }
}

impl From<HostDraftPayload> for HostEntry {
    /// Creates a **manual** host out of the form payload.
    /// `source` is forced to be `Manual` (the form only ever authors manual entries);
    /// optional fields left blank collapse to `None`, so an empty identity path never reads
    /// as `hasKey`, and an empty password is not persisted. The form does not set key-setup
    /// metadata (`password_auth_disabled`, `key_setup_date`) or the SSH-config rename origin —
    /// `upsert_host_entry` carries them over across an edit.
    fn from(payload: HostDraftPayload) -> Self {
        // The frontend already trims; an exactly-empty string collapses to `None` as a
        // final safeguard. The password is not trimmed — its bytes are kept verbatim.
        let non_empty = |s: Option<String>| s.filter(|v| !v.is_empty());
        let monitoring: WatchMode = payload.monitoring.map(Into::into).unwrap_or_default();
        HostEntry {
            name: payload.name,
            hostname: payload.hostname,
            user: payload.user,
            port: payload.port,
            identity_file: non_empty(payload.identity_file),
            // Only read from `~/.ssh/config`; `upsert_host_entry` carries it over.
            identities_only: false,
            password: non_empty(payload.password),
            proxy_jump: non_empty(payload.proxy_jump),
            tags: payload.tags,
            notes: non_empty(payload.notes),
            icon: non_empty(payload.icon),
            source: EntryOrigin::Manual,
            original_ssh_host: None,
            monitoring,
            // Port 0 cannot be dialed, and an SSH host has nothing to probe: discard
            // both, so that a later mode switch cannot inherit an outdated target.
            monitor_port: payload
                .monitor_port
                .filter(|&p| p != 0 && monitoring == WatchMode::TcpPort),
            local_forwards: payload.local_forwards.into_iter().map(Into::into).collect(),
            tunnel_autostart: payload.tunnel_autostart,
            forward_agent: payload.forward_agent,
            key_setup_date: None,
            password_auth_disabled: None,
        }
    }
}
