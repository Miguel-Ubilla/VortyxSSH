//! Management of SSH connections.
//!
//! Connections that are handed off to the system SSH binary.
//! It also supplies a russh-based client for live metrics.

use serde::{Deserialize, Deserializer, Serialize};

use crate::ssh::forwarding::PortForward;

/// Says where a host entry came from.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(rename_all = "snake_case")]
pub enum EntryOrigin {
    /// Brought in from `~/.ssh/config` when starting up.
    SshConfig,
    /// Added by hand using the host form.
    #[default]
    Manual,
}

/// The way a host is monitored on the dashboard.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum WatchMode {
    /// An SSH session kept live, with shell metrics — this is the default.
    #[default]
    Ssh,
    /// Just a TCP connect, without any login. Meant for devices that reply to SSH but
    /// lack a POSIX shell to gather metrics from, such as network appliances.
    // The wire and the form spell this in different ways; both are accepted, since a
    // rejected value makes the entire file fail and drags every manual host down.
    #[serde(alias = "tcp", alias = "tcpPort")]
    TcpPort,
}

impl WatchMode {
    /// Keeps the default completely out of `hosts.toml`.
    fn needs_login(&self) -> bool {
        matches!(self, Self::Ssh)
    }
}

/// One host entry that SSH connections use.
///
/// It is filled in from `~/.ssh/config` (by way of the parser) or from
/// `~/.config/vortyx-desktop/hosts.toml` (manual entries created through the host form).
#[derive(Clone, Serialize, Deserialize)]
pub struct HostEntry {
    /// Name shown / alias (e.g. `"web-prod-1"`).
    pub name: String,
    /// Hostname or IP address to connect with.
    pub hostname: String,
    /// SSH user. When none is given it defaults to `"root"`.
    #[serde(default = "fallback_user")]
    pub user: String,
    /// SSH port. When none is given it defaults to `22`.
    #[serde(default = "fallback_port")]
    pub port: u16,
    /// Location of the private key file (e.g. `~/.ssh/id_ed25519`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub identity_file: Option<String>,
    /// Present just the key of the identity file (the default keys if there is none),
    /// even when it comes from the agent: `IdentitiesOnly yes`. Otherwise an agent that
    /// holds many keys would first exhaust the server's `MaxAuthTries`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub identities_only: bool,
    /// Password used for password-based authentication (discouraged, meant for initial setup).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub password: Option<String>,
    /// Alias of the ProxyJump host (for setups with a bastion / jump host).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub proxy_jump: Option<String>,
    /// Tags for organisation (e.g. `["production", "web"]`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    /// Notes in free text about this host.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub notes: Option<String>,
    /// Picture for the host's card in place of its initials: a `data:image/png;base64,…`
    /// URI that the form has already scaled down, keeping its proportions.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    /// The origin of this entry.
    #[serde(default)]
    pub source: EntryOrigin,
    /// Host name as it was in `~/.ssh/config`, when this host has been renamed.
    /// It stops duplicate entries from appearing when a SSH-config host is renamed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub original_ssh_host: Option<String>,
    /// The way this host is monitored.
    #[serde(default, skip_serializing_if = "WatchMode::needs_login")]
    pub monitoring: WatchMode,
    /// Port used by the reachability probe. If unset, `port` is used instead.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub monitor_port: Option<u16>,
    /// Local port forwards (`ssh -L`) that this host's tunnel carries.
    #[serde(
        default,
        skip_serializing_if = "Vec::is_empty",
        deserialize_with = "forwards_roundtrip_filter"
    )]
    pub local_forwards: Vec<PortForward>,
    /// Bring the tunnel up as soon as Vortyx SSH starts.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub tunnel_autostart: bool,
    /// Make the local SSH agent available to this host's terminals (`ssh -A`). Anyone
    /// who has root on the host can use it while a terminal is open, hence it is opt-in.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub forward_agent: bool,

    // -----------------------------------------------------------------------
    // Metadata for the automatic SSH key setup
    // -----------------------------------------------------------------------
    /// Date on which Vortyx SSH configured the SSH key (ISO 8601 format).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub key_setup_date: Option<String>,
    /// Tells if password authentication was turned off on the server.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub password_auth_disabled: Option<bool>,
}

impl std::fmt::Debug for HostEntry {
    /// Prints all the fields apart from the login password, so a `{:?}` in a log line
    /// or in a panic message can never leak it.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Host")
            .field("name", &self.name)
            .field("hostname", &self.hostname)
            .field("user", &self.user)
            .field("port", &self.port)
            .field("identity_file", &self.identity_file)
            .field("password", &self.password.as_ref().map(|_| "<redacted>"))
            .finish_non_exhaustive()
    }
}

/// Reads the forwards individually, discarding a rule that cannot be read and
/// warning about it: if it failed, the whole file would fail, and every manual host too.
fn forwards_roundtrip_filter<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<Vec<PortForward>, D::Error> {
    Ok(Vec::<String>::deserialize(d)?
        .into_iter()
        .filter_map(|spec| {
            spec.parse()
                .map_err(|e| tracing::warn!(error = %e, "port forward skipped"))
                .ok()
        })
        .collect())
}

fn fallback_user() -> String {
    std::env::var("USER")
        .or_else(|_| std::env::var("LOGNAME"))
        .unwrap_or_else(|_| String::from("root"))
}

fn fallback_port() -> u16 {
    22
}

impl Default for HostEntry {
    fn default() -> Self {
        Self {
            name: String::new(),
            hostname: String::new(),
            user: fallback_user(),
            port: fallback_port(),
            identity_file: None,
            identities_only: false,
            password: None,
            proxy_jump: None,
            tags: Vec::new(),
            notes: None,
            icon: None,
            source: EntryOrigin::default(),
            original_ssh_host: None,
            monitoring: WatchMode::default(),
            monitor_port: None,
            local_forwards: Vec::new(),
            tunnel_autostart: false,
            forward_agent: false,
            key_setup_date: None,
            password_auth_disabled: None,
        }
    }
}

/// Connection status of a host at runtime. It is never serialised to disk.
#[derive(Debug, Clone, Default, PartialEq)]
pub enum LinkState {
    /// So far no connection attempt has been made.
    #[default]
    Untested,
    /// A connection attempt is under way at the moment.
    Dialing,
    /// The host has a connection.
    Online,
    /// The most recent connection attempt failed, giving the message provided.
    Down(String),
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A `hosts.toml` that already exists is older than the monitoring fields, and
    /// writing one back must not add them — for a host that nobody modified, the
    /// file has to remain byte-identical.
    #[test]
    fn case_monitoring_default_round_trips_without_touching_the_file() {
        let host: HostEntry = toml::from_str("name = \"web\"\nhostname = \"10.0.0.1\"\n")
            .expect("a host without the monitoring fields still parses");
        assert_eq!(host.monitoring, WatchMode::Ssh);
        assert_eq!(host.monitor_port, None);

        let written = toml::to_string(&host).expect("serialize");
        assert!(!written.contains("monitoring"), "{written}");
        assert!(!written.contains("monitor_port"), "{written}");
    }

    /// The wire and the form write the mode in different ways, so a hand-edited
    /// file may well contain either — and a rejected value makes the entire file
    /// fail, dragging every manual host down with it.
    #[test]
    fn case_other_spellings_of_the_mode_are_accepted() {
        for spelling in ["tcp_port", "tcp", "tcpPort"] {
            let host: HostEntry = toml::from_str(&format!(
                "name = \"fw\"\nhostname = \"10.0.0.9\"\nmonitoring = \"{spelling}\"\n"
            ))
            .unwrap_or_else(|e| panic!("'{spelling}' should parse: {e}"));
            assert_eq!(host.monitoring, WatchMode::TcpPort);
        }
    }

    /// A typo made by hand costs only the rule that contains it, and not the file.
    #[test]
    fn case_unreadable_forward_is_skipped_not_fatal() {
        let host: HostEntry = toml::from_str(
            "name = \"nas\"\nhostname = \"10.0.0.5\"\n\
             local_forwards = [\"9443:localhost:9443\", \"94430:localhost\"]\n",
        )
        .expect("a bad rule must not fail the host");
        let specs: Vec<String> = host
            .local_forwards
            .iter()
            .map(ToString::to_string)
            .collect();
        assert_eq!(specs, ["9443:localhost:9443"]);
    }

    #[test]
    fn case_reachability_host_persists_its_mode_and_probe_port() {
        let host = HostEntry {
            name: String::from("fw"),
            hostname: String::from("10.0.0.9"),
            monitoring: WatchMode::TcpPort,
            monitor_port: Some(8443),
            ..HostEntry::default()
        };

        let written = toml::to_string(&host).expect("serialize");
        let read: HostEntry = toml::from_str(&written).expect("deserialize");

        assert_eq!(read.monitoring, WatchMode::TcpPort);
        assert_eq!(read.monitor_port, Some(8443));
    }
}
