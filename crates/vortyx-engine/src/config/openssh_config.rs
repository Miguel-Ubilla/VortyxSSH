//! Parses the `~/.ssh/config` file.
//!
//! Directives handled: `HostEntry`, `HostName`, `User`, `Port`, `IdentityFile`,
//! `IdentitiesOnly`, `ProxyJump`, `PortForward`, `ForwardAgent` and `Include`.
//! Wildcard `HostEntry` and `Match` blocks are skipped, with the exception that a
//! `ForwardAgent no` there, or in the global section, withholds the agent from every host
//! that follows.
//!
//! The source file is **never altered**.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use crate::ssh::entry::{EntryOrigin, HostEntry};
use crate::ssh::forwarding::PortForward;

/// Takes the text of an SSH config file and returns every host that is not a wildcard.
///
/// Entries of `HostEntry *` are skipped without any notice.
/// `Include` recursion stops at 3 levels so that cycles are avoided; relative
/// patterns are resolved against `~/.ssh`, which is what `ssh_config(5)` specifies for a
/// user configuration.
pub fn import_openssh_config(content: &str) -> Vec<HostEntry> {
    let mut visited: HashSet<PathBuf> = HashSet::new();
    parse_text(
        content,
        include_root().as_deref(),
        0,
        &mut visited,
        &mut false,
    )
}

/// Reads an SSH config file from disk and parses it.
///
/// # Errors
/// Fails if the file cannot be read.
pub fn read_config_file(path: &Path) -> anyhow::Result<Vec<HostEntry>> {
    let content = std::fs::read_to_string(path)
        .map_err(|e| anyhow::anyhow!("Failed to read {}: {}", path.display(), e))?;
    let base = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .map_or_else(include_root, |p| Some(p.to_path_buf()));
    let mut visited: HashSet<PathBuf> = HashSet::new();
    Ok(parse_text(
        &content,
        base.as_deref(),
        0,
        &mut visited,
        &mut false,
    ))
}

/// `~/.ssh` — the place against which `ssh_config(5)` resolves a relative `Include` in a
/// user configuration. It is never the process working directory.
fn include_root() -> Option<PathBuf> {
    dirs::home_dir().map(|h| h.join(".ssh"))
}

// ---------------------------------------------------------------------------
// Private helper functions
// ---------------------------------------------------------------------------

/// A `ForwardAgent no` located where this parser reads no hosts — the global section, a
/// wildcard `HostEntry`, a `Match` — sets `agent_barred`, since ssh(1) may apply it first
/// to any host that follows. It is shared with the files an `Include` brings in,
/// which ssh(1) reads inline.
fn parse_text(
    content: &str,
    base: Option<&Path>,
    depth: usize,
    visited: &mut HashSet<PathBuf>,
    agent_barred: &mut bool,
) -> Vec<HostEntry> {
    if depth > 3 {
        return Vec::new();
    }

    let mut hosts: Vec<HostEntry> = Vec::new();
    let mut current: Option<HostEntry> = None;
    // Hosts brought in by an Include located inside a Host block. They are appended after
    // the enclosing host is flushed, so the list preserves the config's own order.
    let mut deferred: Vec<HostEntry> = Vec::new();
    // True while we are within a wildcard `HostEntry *` block (directives are skipped).
    let mut in_wildcard = false;
    // ForwardAgent follows first-wins, like ssh(1): a later `yes` in the same block
    // must not enable what an earlier `no` left disabled.
    let mut agent_seen = false;
    // IdentitiesOnly behaves the same way.
    let mut identities_seen = false;

    for raw_line in content.lines() {
        let line = cut_comment(raw_line).trim().to_string();
        if line.is_empty() {
            continue;
        }

        let Some((keyword, value)) = split_pair(&line) else {
            continue;
        };

        match keyword.to_lowercase().as_str() {
            "host" => {
                // Flush the preceding host before a new block begins.
                if let Some(h) = current.take() {
                    hosts.push(h);
                }
                hosts.append(&mut deferred);
                agent_seen = false;
                identities_seen = false;
                in_wildcard = value.contains('*') || value.contains('?');
                if !in_wildcard {
                    let h = HostEntry {
                        name: value.to_string(),
                        source: EntryOrigin::SshConfig,
                        ..HostEntry::default()
                    };
                    current = Some(h);
                } else {
                    current = None;
                }
            }
            "hostname" if !in_wildcard => {
                if let Some(ref mut h) = current {
                    h.hostname = value.to_string();
                }
            }
            "user" if !in_wildcard => {
                if let Some(ref mut h) = current {
                    h.user = value.to_string();
                }
            }
            "port" if !in_wildcard => {
                if let Some(ref mut h) = current
                    && let Ok(p) = value.parse::<u16>()
                {
                    h.port = p;
                }
            }
            "identityfile" if !in_wildcard => {
                if let Some(ref mut h) = current {
                    h.identity_file = Some(resolve_home_path(value));
                }
            }
            "identitiesonly" if !in_wildcard => {
                if let Some(ref mut h) = current
                    && !identities_seen
                {
                    identities_seen = true;
                    match value.to_ascii_lowercase().as_str() {
                        "yes" | "true" => h.identities_only = true,
                        "no" | "false" => {}
                        _ => tracing::warn!(host = %h.name, value, "IdentitiesOnly skipped"),
                    }
                }
            }
            "proxyjump" if !in_wildcard => {
                if let Some(ref mut h) = current {
                    h.proxy_jump = Some(value.to_string());
                }
            }
            "localforward" if !in_wildcard => {
                if let Some(ref mut h) = current {
                    match parse_forward_line(value) {
                        Ok(forward) => h.local_forwards.push(forward),
                        Err(e) => {
                            tracing::warn!(host = %h.name, error = %e, "LocalForward skipped")
                        }
                    }
                }
            }
            // Lending the agent is never read from outside the block of a host, yet a
            // `no` there is still taken into account: working out which host it covers is not
            // done here, so it covers every host that follows. A socket path or `$VAR` refers to
            // another agent, and lending the default one in its place is not what was requested.
            "forwardagent" => {
                let answer = value.to_ascii_lowercase();
                let off = matches!(answer.as_str(), "no" | "false");
                match current {
                    Some(ref mut h) if !agent_seen => {
                        agent_seen = true;
                        match answer.as_str() {
                            "yes" | "true" => h.forward_agent = !*agent_barred,
                            "no" | "false" => h.forward_agent = false,
                            _ => tracing::warn!(host = %h.name, value, "ForwardAgent skipped"),
                        }
                    }
                    None if off => *agent_barred = true,
                    _ => {}
                }
            }
            // The directives of a Match block hold conditionally, not for the host
            // above it; skip them as with a wildcard block — a `PortForward` there
            // must not open a port for a host that never requested it.
            "match" => {
                if let Some(h) = current.take() {
                    hosts.push(h);
                }
                hosts.append(&mut deferred);
                in_wildcard = true;
            }
            // An Include may appear inside a Host block; once it is processed, the enclosing
            // host keeps collecting directives.
            "include" => {
                let sink = if current.is_some() {
                    &mut deferred
                } else {
                    &mut hosts
                };
                for pattern in split_includes(value) {
                    let Some(resolved) = locate_include(&pattern, base) else {
                        tracing::warn!(pattern, "relative Include with no home directory");
                        continue;
                    };
                    let matched = expand_glob(&resolved);
                    if matched.is_empty() {
                        tracing::warn!(pattern = resolved, "Include matched no files");
                    }
                    for path in matched {
                        // Canonicalise so that cycles (symlinks, etc.) are detected.
                        let canonical = path.canonicalize().unwrap_or_else(|e| {
                            tracing::warn!(
                                path = %path.display(),
                                error = %e,
                                "canonicalize failed; symlink-cycle detection disabled for this path"
                            );
                            path.clone()
                        });
                        if !visited.insert(canonical) {
                            continue; // seen before — cycle broken
                        }
                        match std::fs::read_to_string(&path) {
                            Ok(sub) => sink.extend(parse_text(
                                &sub,
                                base,
                                depth + 1,
                                visited,
                                agent_barred,
                            )),
                            Err(e) => {
                                tracing::warn!(path = %path.display(), error = %e, "Include file unreadable")
                            }
                        }
                    }
                }
            }
            _ => {} // Unrecognised directive — ignored without notice.
        }
    }

    // Flush the final pending host, and after it whatever its Include brought in.
    if let Some(h) = current.take() {
        hosts.push(h);
    }
    hosts.append(&mut deferred);

    // Fallback: when HostName was never set, the alias serves as the address.
    for h in &mut hosts {
        if h.hostname.is_empty() {
            h.hostname = h.name.clone();
        }
    }

    hosts
}

/// Parses a `PortForward` value: `[bind_address:]port host:hostport`, the pair of
/// arguments that `ssh_config(5)` accepts, merged into the `ssh -L` notation.
fn parse_forward_line(value: &str) -> Result<PortForward, String> {
    match value.split_whitespace().collect::<Vec<_>>().as_slice() {
        [listen, target] => format!("{listen}:{target}").parse(),
        _ => Err(format!(
            "expected '[bind_address:]port host:hostport', got '{value}'"
        )),
    }
}

/// Strips all text starting at the first `#` (inline comments).
fn cut_comment(line: &str) -> &str {
    match line.find('#') {
        Some(pos) => &line[..pos],
        None => line,
    }
}

/// Breaks `"Keyword Value"` or `"Keyword=Value"` into `("Keyword", "Value")`.
fn split_pair(line: &str) -> Option<(&str, &str)> {
    // Break at the first whitespace or '='.
    let idx = line.find(|c: char| c.is_whitespace() || c == '=')?;
    let keyword = line[..idx].trim();
    let value = line[idx + 1..].trim_start_matches('=').trim();
    if keyword.is_empty() || value.is_empty() {
        None
    } else {
        Some((keyword, value))
    }
}

/// Replaces a leading `~/` with the user's home directory.
fn resolve_home_path(s: &str) -> String {
    if let Some(rest) = s.strip_prefix("~/")
        && let Some(home) = dirs::home_dir()
    {
        return home.join(rest).to_string_lossy().into_owned();
    }
    if s == "~"
        && let Some(home) = dirs::home_dir()
    {
        return home.to_string_lossy().into_owned();
    }
    s.to_string()
}

/// Breaks an `Include` value into the pathnames it holds.
///
/// `ssh_config(5)` permits several pathnames on a single line, and a path with
/// spaces in it may be double-quoted.
fn split_includes(value: &str) -> Vec<String> {
    let mut patterns = Vec::new();
    let mut current = String::new();
    let mut quoted = false;

    for c in value.chars() {
        match c {
            '"' => quoted = !quoted,
            c if c.is_whitespace() && !quoted => {
                if !current.is_empty() {
                    patterns.push(std::mem::take(&mut current));
                }
            }
            c => current.push(c),
        }
    }
    if !current.is_empty() {
        patterns.push(current);
    }
    patterns
}

/// Anchors an `Include` pattern: absolute and `~/` patterns are left as they are, while a
/// relative one is resolved against `base` — never the process working directory.
///
/// Gives `None` if the pattern is relative and no base exists to anchor it to;
/// dropping the include is the only honest choice, because resolving it would
/// quietly read the process working directory.
fn locate_include(pattern: &str, base: Option<&Path>) -> Option<String> {
    let expanded = resolve_home_path(pattern);
    if Path::new(&expanded).is_absolute() {
        return Some(expanded);
    }
    // The base is an actual path rather than a pattern: escape it so that a home directory
    // with `[` or `*` in it cannot swallow the include.
    let base = glob::Pattern::escape(base?.to_str()?);
    Some(format!("{}/{}", base.trim_end_matches('/'), expanded))
}

/// Turns an Include pattern into the files it matches, in a stable order.
///
/// Full glob(7) syntax is supported, as `ssh_config(5)` specifies. Directories that
/// match are skipped.
fn expand_glob(pattern: &str) -> Vec<PathBuf> {
    match glob::glob(pattern) {
        // `glob` returns matches already sorted, which keeps the host list stable.
        Ok(paths) => paths.flatten().filter(|p| p.is_file()).collect(),
        Err(e) => {
            tracing::warn!(pattern, error = %e, "invalid Include pattern");
            Vec::new()
        }
    }
}

// ---------------------------------------------------------------------------
// Unit tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn check_empty_input() {
        assert!(import_openssh_config("").is_empty());
        assert!(import_openssh_config("   \n  \n").is_empty());
    }

    #[test]
    fn check_comments_only() {
        let cfg = "# This is a comment\n# Another comment\n";
        assert!(import_openssh_config(cfg).is_empty());
    }

    #[test]
    fn check_minimal_config() {
        let cfg = "\
Host myserver
    HostName 192.168.1.100
";
        let hosts = import_openssh_config(cfg);
        assert_eq!(hosts.len(), 1);
        assert_eq!(hosts[0].name, "myserver");
        assert_eq!(hosts[0].hostname, "192.168.1.100");
        // default_user() defaults to $USER / $LOGNAME / "root"
        let expected_user = std::env::var("USER")
            .or_else(|_| std::env::var("LOGNAME"))
            .unwrap_or_else(|_| String::from("root"));
        assert_eq!(hosts[0].user, expected_user);
        assert_eq!(hosts[0].port, 22); // default value
    }

    #[test]
    fn check_hostname_fallback_to_name() {
        // When HostName is left out, hostname ought to match the alias.
        let cfg = "\
Host myalias
    User admin
";
        let hosts = import_openssh_config(cfg);
        assert_eq!(hosts.len(), 1);
        assert_eq!(hosts[0].hostname, "myalias");
    }

    #[test]
    fn check_full_config_all_fields() {
        let cfg = "\
Host web-prod-1
    HostName 192.168.1.10
    User deploy
    Port 2222
    IdentityFile ~/.ssh/id_ed25519
    ProxyJump bastion
";
        let hosts = import_openssh_config(cfg);
        assert_eq!(hosts.len(), 1);
        let h = &hosts[0];
        assert_eq!(h.name, "web-prod-1");
        assert_eq!(h.hostname, "192.168.1.10");
        assert_eq!(h.user, "deploy");
        assert_eq!(h.port, 2222);
        assert!(
            h.identity_file
                .as_deref()
                .unwrap_or("")
                .contains("id_ed25519")
        );
        assert_eq!(h.proxy_jump.as_deref(), Some("bastion"));
    }

    #[test]
    fn check_multiple_hosts() {
        let cfg = "\
Host web
    HostName 10.0.0.1
    User ubuntu

Host db
    HostName 10.0.0.2
    User postgres
    Port 5432
";
        let hosts = import_openssh_config(cfg);
        assert_eq!(hosts.len(), 2);
        assert_eq!(hosts[0].name, "web");
        assert_eq!(hosts[1].name, "db");
        assert_eq!(hosts[1].port, 5432);
    }

    #[test]
    fn check_wildcard_host_ignored() {
        let cfg = "\
Host *
    User ubuntu
    ServerAliveInterval 60

Host realhost
    HostName 10.0.0.1
";
        let hosts = import_openssh_config(cfg);
        // The non-wildcard host alone should get imported.
        assert_eq!(hosts.len(), 1);
        assert_eq!(hosts[0].name, "realhost");
        // The wildcard User must NOT leak into realhost.
        // (Wildcard defaults are not applied — by design, they are just skipped.)
    }

    #[test]
    fn check_proxy_jump() {
        let cfg = "\
Host bastion
    HostName jump.example.com
    User ops

Host internal
    HostName 192.168.100.50
    User admin
    ProxyJump bastion
";
        let hosts = import_openssh_config(cfg);
        assert_eq!(hosts.len(), 2);
        let internal = hosts.iter().find(|h| h.name == "internal").unwrap();
        assert_eq!(internal.proxy_jump.as_deref(), Some("bastion"));
    }

    #[test]
    fn check_nonstandard_port() {
        let cfg = "Host custom\n    HostName 1.2.3.4\n    Port 22022\n";
        let hosts = import_openssh_config(cfg);
        assert_eq!(hosts[0].port, 22022);
    }

    #[test]
    fn check_case_insensitive_keywords() {
        // Keywords in an OpenSSH config are not case-sensitive.
        let cfg = "\
host server1
    hostname 10.0.0.1
    user admin
    port 2222
";
        let hosts = import_openssh_config(cfg);
        assert_eq!(hosts.len(), 1);
        assert_eq!(hosts[0].hostname, "10.0.0.1");
        assert_eq!(hosts[0].user, "admin");
        assert_eq!(hosts[0].port, 2222);
    }

    #[test]
    fn check_inline_comment() {
        let cfg = "Host srv # this is a comment\n    HostName 1.2.3.4\n";
        let hosts = import_openssh_config(cfg);
        // "srv # this is a comment" — the name has to be trimmed
        // Note: our strip_comment drops '#' and whatever follows, so name = "srv"
        assert_eq!(hosts.len(), 1);
        assert_eq!(hosts[0].name, "srv");
    }

    #[test]
    fn check_source_is_ssh_config() {
        let cfg = "Host test\n    HostName 1.2.3.4\n";
        let hosts = import_openssh_config(cfg);
        assert_eq!(hosts[0].source, crate::ssh::entry::EntryOrigin::SshConfig);
    }

    #[test]
    fn check_local_forwards() {
        let cfg = "\
Host nas
    HostName 10.0.0.5
    LocalForward 9443 127.0.0.1:9443
    LocalForward localhost:5432 db.internal:5432
    LocalForward [::1]:8080 [fe80::1]:80
";
        let hosts = import_openssh_config(cfg);
        let specs: Vec<String> = hosts[0]
            .local_forwards
            .iter()
            .map(ToString::to_string)
            .collect();
        assert_eq!(
            specs,
            [
                "9443:127.0.0.1:9443",
                "localhost:5432:db.internal:5432",
                "[::1]:8080:[fe80::1]:80",
            ]
        );
    }

    #[test]
    fn check_unusable_local_forward_skipped() {
        // A Unix-socket forward, a missing target and a bad port are each
        // dropped individually; the host and its valid forward remain.
        let cfg = "\
Host nas
    LocalForward /tmp/local.sock /run/remote.sock
    LocalForward 9443
    LocalForward 99999 localhost:80
    LocalForward 3000 localhost:3000
";
        let hosts = import_openssh_config(cfg);
        assert_eq!(hosts.len(), 1);
        assert_eq!(hosts[0].local_forwards.len(), 1);
        assert_eq!(
            hosts[0].local_forwards[0].to_string(),
            "3000:localhost:3000"
        );
    }

    #[test]
    fn check_match_block_not_attached_to_previous_host() {
        let cfg = "\
Host web
    HostName 10.0.0.1

Match host db*
    User postgres
    LocalForward 0.0.0.0:3306 db:3306

Host api
    HostName 10.0.0.2
";
        let hosts = import_openssh_config(cfg);
        assert_eq!(hosts.len(), 2);
        assert!(hosts[0].local_forwards.is_empty());
        assert_ne!(hosts[0].user, "postgres");
        assert_eq!(hosts[1].name, "api");
        assert_eq!(hosts[1].hostname, "10.0.0.2");
    }

    #[test]
    fn check_wildcard_local_forward_ignored() {
        let cfg = "\
Host *
    LocalForward 8080 localhost:80

Host web
    HostName 10.0.0.1
";
        let hosts = import_openssh_config(cfg);
        assert!(hosts[0].local_forwards.is_empty());
    }

    #[test]
    fn check_forward_agent() {
        let cfg = "\
Host bastion
    ForwardAgent yes
Host lab
    ForwardAgent True
Host web
    ForwardAgent no
Host plain
    HostName 10.0.0.1
";
        let hosts = import_openssh_config(cfg);
        let forwarding: Vec<bool> = hosts.iter().map(|h| h.forward_agent).collect();
        assert_eq!(forwarding, [true, true, false, false]);
    }

    #[test]
    fn check_forward_agent_first_value_wins() {
        let cfg = "\
Host web
    ForwardAgent no
    ForwardAgent yes
Host db
    ForwardAgent yes
";
        let hosts = import_openssh_config(cfg);
        assert!(
            !hosts[0].forward_agent,
            "a later yes overrode an earlier no"
        );
        assert!(hosts[1].forward_agent, "the next block starts afresh");
    }

    #[test]
    fn check_identities_only_first_value_wins() {
        let cfg = "\
Host app01
    IdentityFile ~/.ssh/app01-admin.pub
    IdentitiesOnly yes
    IdentitiesOnly no
Host db
    IdentitiesOnly no
    IdentitiesOnly yes
Host *
    IdentitiesOnly yes
Host web
    HostName 10.0.0.1
";
        let hosts = import_openssh_config(cfg);
        let only: Vec<bool> = hosts.iter().map(|h| h.identities_only).collect();
        assert_eq!(only, [true, false, false]);
    }

    #[test]
    fn check_forward_agent_to_another_socket_skipped() {
        // A path or `$VAR` refers to a different agent; lending the default one
        // in its place would expose keys the config never intended to share.
        let cfg = "\
Host a
    ForwardAgent /run/user/1000/other.sock
Host b
    ForwardAgent $OTHER_SOCK
";
        let hosts = import_openssh_config(cfg);
        assert!(hosts.iter().all(|h| !h.forward_agent));
    }

    #[test]
    fn check_wildcard_forward_agent_ignored() {
        let cfg = "\
Host *
    ForwardAgent yes

Host web
    HostName 10.0.0.1
";
        let hosts = import_openssh_config(cfg);
        assert!(!hosts[0].forward_agent);
    }

    #[test]
    fn check_an_earlier_general_no_keeps_the_agent_home() {
        // ssh(1) takes the first applicable value, so a `no` coming from the global
        // section, a wildcard block or a Match block preceding a host wins over
        // the `yes` set by that host itself.
        for general in [
            "ForwardAgent no\n",
            "Host *\n    ForwardAgent no\n",
            "Host *.internal\n    ForwardAgent no\n",
            "Match all\n    ForwardAgent no\n",
        ] {
            let cfg = format!("{general}Host web\n    ForwardAgent yes\n");
            let hosts = import_openssh_config(&cfg);
            assert!(!hosts[0].forward_agent, "{general:?} did not win");
        }
    }

    #[test]
    fn check_a_later_general_no_leaves_an_earlier_yes() {
        let cfg = "\
Host web
    ForwardAgent yes

Host *
    ForwardAgent no
";
        let hosts = import_openssh_config(cfg);
        assert!(hosts[0].forward_agent);
    }

    #[test]
    fn check_equals_separator() {
        // Certain configs use '=' in place of a space.
        let cfg = "Host=myhost\n    HostName=10.0.0.1\n    User=admin\n";
        let hosts = import_openssh_config(cfg);
        assert_eq!(hosts.len(), 1);
        assert_eq!(hosts[0].hostname, "10.0.0.1");
        assert_eq!(hosts[0].user, "admin");
    }
}
