//! Resolution of `ProxyJump` chains.
//!
//! The `ProxyJump` value of a [`HostEntry`] (`bastion`, `ops@jump:2222`,
//! `first,second`, …) is converted into the ordered list of hosts to connect
//! to **ahead of** the target, starting with the one closest to the local machine.
//!
//! Every hop is searched in the known host list — the merged `hosts.toml` +
//! `~/.ssh/config` entries — so a jump alias takes over that entry's `HostName`,
//! `User`, `Port` and `IdentityFile`, just as an `ssh -J` hop is resolved
//! via `ssh_config`. A hop that matches no known entry is used as-is, as a
//! plain hostname.
//!
//! No side effects and no I/O: [`expand_chain`] receives the known hosts as a
//! parameter, which lets it be unit-tested without touching the filesystem.

use anyhow::{Context, anyhow, bail};

use crate::ssh::entry::HostEntry;

/// Maximum number of hops in a resolved chain, and also the maximum depth of
/// the expansion recursion. A longer chain is nearly always a configuration
/// error.
const HOP_LIMIT: usize = 10;

/// A single hop extracted from a `ProxyJump` value: `[user@]host[:port]`.
#[derive(Debug, PartialEq)]
struct HopSpec {
    user: Option<String>,
    host: String,
    port: Option<u16>,
}

/// State of a chain traversal that is still running.
struct ChainWalk {
    /// Hops resolved up to now, in connection order.
    chain: Vec<HostEntry>,
    /// Hops whose own `ProxyJump` is currently being expanded, together with
    /// the target that began the traversal. Entering any of these again is a
    /// cycle; the length equals the recursion depth.
    active: Vec<HostEntry>,
}

/// Computes the complete jump chain of `target` using the `known` host list.
///
/// The hosts come back in connection order: the first is reached straight from
/// this machine, every following one through the one before it, and `target`
/// itself through the final one. An empty vector means "connect directly" —
/// either there is no `ProxyJump`, or the OpenSSH `ProxyJump none` opt-out is set.
///
/// The `proxy_jump` of each returned host is cleared: the chain is already
/// flattened, so a caller that connects hop by hop must not expand it a second time.
///
/// # Errors
/// Fails if a hop is unusable, if the chain refers back to itself (a cycle), or
/// if it goes beyond [`HOP_LIMIT`] hops. A host that names a bastion never
/// resolves to an empty chain: the only other choice would be to connect
/// directly to the target, bypassing the bastion that is its sole route.
pub fn expand_chain(target: &HostEntry, known: &[HostEntry]) -> anyhow::Result<Vec<HostEntry>> {
    let Some(spec) = proxy_jump_value(target) else {
        return Ok(Vec::new());
    };

    let mut walk = ChainWalk {
        chain: Vec::new(),
        // Start with the target included so `A -> B -> A` is detected as a cycle.
        active: vec![target.clone()],
    };
    walk.unfold(spec, known)?;
    Ok(walk.chain)
}

/// Returns the effective `ProxyJump` value of `host`, or `None` if it connects
/// directly. An empty value and the OpenSSH `none` opt-out both imply "direct".
pub(crate) fn proxy_jump_value(host: &HostEntry) -> Option<&str> {
    let value = host.proxy_jump.as_deref()?.trim();
    if value.is_empty() || value.eq_ignore_ascii_case("none") {
        None
    } else {
        Some(value)
    }
}

impl ChainWalk {
    /// Adds the hops of `spec` to the chain, beginning with the closest one.
    ///
    /// Just the *first* hop of a list brings bastions of its own. This mirrors
    /// `ssh`: with `ProxyJump a,b` it gets to `b` using `-J a` on the command
    /// line, and a jump list given on the command line makes it disregard the
    /// `ProxyJump` configured for `b`. `a` is then reached with a plain `ssh`,
    /// which does honour its `ProxyJump` — so nested bastions keep working, one
    /// level down from each list.
    fn unfold(&mut self, spec: &str, known: &[HostEntry]) -> anyhow::Result<()> {
        let hops = read_hop_spec(spec)?;

        for (index, hop) in hops.iter().enumerate() {
            let mut host = expand_hop(hop, known);

            if self.active.iter().any(|h| is_same_hop(h, &host)) {
                bail!("ProxyJump cycle detected at '{}'", host.name);
            }
            let nested = if index == 0 {
                proxy_jump_value(&host)
            } else {
                None
            };
            if let Some(nested) = nested {
                if self.active.len() > HOP_LIMIT {
                    bail!("ProxyJump chain nested deeper than {HOP_LIMIT} hops");
                }
                self.active.push(host.clone());
                let expanded = self.unfold(nested, known);
                self.active.pop();
                expanded?;
            }

            if self.chain.len() >= HOP_LIMIT {
                bail!("ProxyJump chain longer than {HOP_LIMIT} hops");
            }
            host.proxy_jump = None;
            self.chain.push(host);
        }
        Ok(())
    }
}

/// Tells whether two hops are the same machine — either the same alias, or the
/// same endpoint known by another name. It is only ever checked against hops
/// still under expansion, so a match is a back-edge rather than a repetition.
fn is_same_hop(a: &HostEntry, b: &HostEntry) -> bool {
    a.name == b.name || (a.user == b.user && a.hostname == b.hostname && a.port == b.port)
}

/// Converts a single parsed hop into a [`HostEntry`] ready to connect to.
///
/// A hop that names a known entry takes over all of that entry's connection
/// settings; any other hop turns into a bare host with the default user and
/// port. A `user@` or `:port` written explicitly in the spec always overrides
/// the inherited value.
fn expand_hop(spec: &HopSpec, known: &[HostEntry]) -> HostEntry {
    // A host imported from `~/.ssh/config` and renamed afterwards retains its
    // original alias, which is still what the `ProxyJump` of every other entry
    // refers to — yet an entry whose own name is that alias takes priority.
    let entry = known.iter().find(|h| h.name == spec.host).or_else(|| {
        known
            .iter()
            .find(|h| h.original_ssh_host.as_deref() == Some(spec.host.as_str()))
    });

    let mut host = match entry {
        Some(h) => h.clone(),
        None => {
            // There is nothing to inherit. Logging is useful here: an alias meant
            // to match an entry will be resolved through DNS instead.
            tracing::debug!(
                hop = %spec.host,
                "ProxyJump hop matches no known host; using it as a hostname"
            );
            HostEntry {
                name: spec.host.clone(),
                hostname: spec.host.clone(),
                ..HostEntry::default()
            }
        }
    };
    if let Some(user) = &spec.user {
        host.user = user.clone();
    }
    if let Some(port) = spec.port {
        host.port = port;
    }
    // A known entry can leave out HostName; the alias then serves as the address
    // (the same fallback that the ssh_config parser uses).
    if host.hostname.is_empty() {
        host.hostname = host.name.clone();
    }
    host
}

/// Breaks a `ProxyJump` value into its comma-separated hops, closest first.
///
/// # Errors
/// A single unusable hop makes the entire value fail. Discarding it would make
/// the route shorter, and discarding the sole hop would connect directly to the
/// target — bypassing the bastion the value is there to name.
fn read_hop_spec(value: &str) -> anyhow::Result<Vec<HopSpec>> {
    value.split(',').map(read_hop).collect()
}

/// Parses one `[user@]host[:port]` hop. IPv6 literals in brackets
/// (`[2001:db8::1]:2222`) are accepted, in line with `ssh -J`.
fn read_hop(hop: &str) -> anyhow::Result<HopSpec> {
    let hop = hop.trim();
    if hop.is_empty() {
        bail!("empty ProxyJump hop");
    }

    // Split at the last '@': a username cannot include one, and neither can a host.
    let (user, rest) = match hop.rsplit_once('@') {
        Some((user, rest)) if !user.is_empty() => (Some(user.to_string()), rest),
        _ => (None, hop),
    };

    let (host, port) =
        split_endpoint(rest).map_err(|e| anyhow!("unusable ProxyJump hop '{hop}': {e:#}"))?;
    if host.is_empty() {
        bail!("ProxyJump hop '{hop}' has no host");
    }
    Ok(HopSpec {
        user,
        host: host.to_string(),
        port,
    })
}

/// Separates `host`, `host:port`, `[v6]` or `[v6]:port` into its two components.
fn split_endpoint(rest: &str) -> anyhow::Result<(&str, Option<u16>)> {
    // `end` is the position of the ']' within the stripped string, which is the
    // last character of the address between the brackets.
    if let Some(end) = rest.strip_prefix('[').and_then(|r| r.find(']')) {
        let host = &rest[1..=end];
        let trailer = &rest[end + 2..];
        if trailer.is_empty() {
            return Ok((host, None));
        }
        let port = trailer
            .strip_prefix(':')
            .with_context(|| format!("trailing '{trailer}' after ']'"))?;
        return Ok((host, Some(parse_hop_port(port)?)));
    }
    // A colon outside brackets delimits the port only if it is the single one;
    // a bare IPv6 literal contains several and has no port.
    match rest.split_once(':') {
        Some((host, port)) if !port.contains(':') => Ok((host, Some(parse_hop_port(port)?))),
        _ => Ok((rest, None)),
    }
}

/// Parses the port of a hop. Zero is refused just as `ssh` refuses it — it
/// cannot identify a listening service.
fn parse_hop_port(value: &str) -> anyhow::Result<u16> {
    match value.parse::<u16>() {
        Ok(0) | Err(_) => bail!("'{value}' is not a valid port"),
        Ok(port) => Ok(port),
    }
}

// ---------------------------------------------------------------------------
// Test suite
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    fn host(name: &str, hostname: &str) -> HostEntry {
        HostEntry {
            name: name.to_string(),
            hostname: hostname.to_string(),
            user: "ops".to_string(),
            ..HostEntry::default()
        }
    }

    fn jumping(name: &str, hostname: &str, via: &str) -> HostEntry {
        HostEntry {
            proxy_jump: Some(via.to_string()),
            ..host(name, hostname)
        }
    }

    fn names(chain: &[HostEntry]) -> Vec<&str> {
        chain.iter().map(|h| h.name.as_str()).collect()
    }

    // --- parsing of specs --------------------------------------------------

    #[test]
    fn verifies_parses_a_bare_alias() {
        assert_eq!(
            read_hop_spec("bastion").unwrap(),
            vec![HopSpec {
                user: None,
                host: "bastion".into(),
                port: None
            }]
        );
    }

    #[test]
    fn verifies_parses_user_host_and_port() {
        assert_eq!(
            read_hop_spec("ops@jump.example.com:2222").unwrap(),
            vec![HopSpec {
                user: Some("ops".into()),
                host: "jump.example.com".into(),
                port: Some(2222)
            }]
        );
    }

    #[test]
    fn verifies_parses_a_multi_hop_value_in_order() {
        let hops = read_hop_spec("first, ops@second:2222").unwrap();
        assert_eq!(hops.len(), 2);
        assert_eq!(hops[0].host, "first");
        assert_eq!(hops[1].host, "second");
        assert_eq!(hops[1].port, Some(2222));
    }

    #[test]
    fn verifies_parses_ipv6_literals() {
        let bare = read_hop_spec("2001:db8::1").unwrap();
        assert_eq!(bare[0].host, "2001:db8::1");
        assert_eq!(bare[0].port, None);

        let bracketed = read_hop_spec("ops@[2001:db8::1]:2222").unwrap();
        assert_eq!(bracketed[0].host, "2001:db8::1");
        assert_eq!(bracketed[0].port, Some(2222));
        assert_eq!(bracketed[0].user.as_deref(), Some("ops"));

        assert_eq!(read_hop_spec("[2001:db8::1]").unwrap()[0].port, None);
    }

    #[test]
    fn verifies_rejects_unusable_hops() {
        // Discarding any of these would quietly make the route shorter.
        for value in [
            "",
            " , ",
            "host:not-a-port",
            "host:",
            "host:70000",
            "host:0",
            "gw: 2222",
            "ops@",
            "[2001:db8::1]junk:22",
            "first,bad:port",
        ] {
            assert!(
                read_hop_spec(value).is_err(),
                "expected '{value}' to be rejected"
            );
        }
    }

    // --- resolving chains --------------------------------------------------

    #[test]
    fn case_no_proxy_jump_means_no_chain() {
        let target = host("web", "10.0.0.1");
        assert!(expand_chain(&target, &[]).unwrap().is_empty());
    }

    #[test]
    fn verifies_proxy_jump_none_opts_out() {
        let target = jumping("web", "10.0.0.1", "none");
        assert!(expand_chain(&target, &[]).unwrap().is_empty());
    }

    #[test]
    fn case_malformed_value_fails_instead_of_connecting_direct() {
        // This is the purpose of the module: an empty chain must never be
        // returned silently for a host that names a bastion.
        let target = jumping("internal", "192.168.100.50", "public-proxy:22x");
        assert!(expand_chain(&target, &[]).is_err());
    }

    #[test]
    fn verifies_resolves_an_alias_against_the_known_hosts() {
        // The bug as reported: `ProxyJump public-proxy`, where `public-proxy` is
        // a different entry of that same config.
        let known = vec![HostEntry {
            port: 2222,
            identity_file: Some("/keys/proxy".into()),
            ..host("public-proxy", "proxy.example.com")
        }];
        let target = jumping("internal", "192.168.100.50", "public-proxy");

        let chain = expand_chain(&target, &known).unwrap();
        assert_eq!(chain.len(), 1);
        assert_eq!(chain[0].hostname, "proxy.example.com");
        assert_eq!(chain[0].user, "ops");
        assert_eq!(chain[0].port, 2222);
        assert_eq!(chain[0].identity_file.as_deref(), Some("/keys/proxy"));
    }

    #[test]
    fn verifies_resolves_a_chain_parsed_straight_from_an_ssh_config() {
        // Full round trip across the two halves that have to agree: the resolver
        // searches jump aliases in exactly what the parser outputs.
        let cfg = "\
Host public-proxy
    HostName proxy.example.com
    User ops

Host internal
    HostName 192.168.100.50
    User admin
    ProxyJump public-proxy
";
        let hosts = crate::config::openssh_config::import_openssh_config(cfg);
        let target = hosts.iter().find(|h| h.name == "internal").unwrap();

        let chain = expand_chain(target, &hosts).unwrap();
        assert_eq!(chain.len(), 1);
        assert_eq!(chain[0].name, "public-proxy");
        assert_eq!(chain[0].hostname, "proxy.example.com");
        assert_eq!(chain[0].user, "ops");
        assert_eq!(chain[0].port, 22);
    }

    #[test]
    fn case_renamed_bastion_is_still_found_under_its_original_alias() {
        // Editing an imported host renames it and stores the original; the
        // ProxyJump of every other entry continues to name the original.
        let known = vec![HostEntry {
            original_ssh_host: Some("public-proxy".into()),
            ..host("Prod Bastion", "proxy.example.com")
        }];
        let target = jumping("internal", "10.0.0.2", "public-proxy");
        assert_eq!(
            expand_chain(&target, &known).unwrap()[0].hostname,
            "proxy.example.com"
        );

        // An entry that holds the alias as its own name beats one that formerly did.
        let known = vec![
            HostEntry {
                original_ssh_host: Some("public-proxy".into()),
                ..host("Prod Bastion", "renamed.example.com")
            },
            host("public-proxy", "proxy.example.com"),
        ];
        assert_eq!(
            expand_chain(&target, &known).unwrap()[0].hostname,
            "proxy.example.com"
        );
    }

    #[test]
    fn verifies_unknown_alias_falls_back_to_a_literal_host() {
        let target = jumping("internal", "10.0.0.2", "jump.example.com");
        let chain = expand_chain(&target, &[]).unwrap();
        assert_eq!(chain.len(), 1);
        assert_eq!(chain[0].hostname, "jump.example.com");
        assert_eq!(chain[0].port, 22);
    }

    #[test]
    fn verifies_explicit_user_and_port_override_the_known_entry() {
        let known = vec![HostEntry {
            port: 2222,
            ..host("public-proxy", "proxy.example.com")
        }];
        let target = jumping("internal", "10.0.0.2", "admin@public-proxy:2022");

        let chain = expand_chain(&target, &known).unwrap();
        assert_eq!(chain[0].hostname, "proxy.example.com"); // inheritance remains
        assert_eq!(chain[0].user, "admin");
        assert_eq!(chain[0].port, 2022);
    }

    #[test]
    fn case_hostname_less_entry_uses_its_alias_as_the_address() {
        let known = vec![HostEntry {
            hostname: String::new(),
            ..host("public-proxy", "")
        }];
        let target = jumping("internal", "10.0.0.2", "public-proxy");
        assert_eq!(
            expand_chain(&target, &known).unwrap()[0].hostname,
            "public-proxy"
        );
    }

    #[test]
    fn verifies_multi_hop_chains_keep_connection_order() {
        let known = vec![host("first", "10.0.0.1"), host("second", "10.0.0.2")];
        let target = jumping("internal", "10.0.0.3", "first,second");

        let chain = expand_chain(&target, &known).unwrap();
        assert_eq!(names(&chain), ["first", "second"]);
    }

    #[test]
    fn case_nested_jump_host_is_connected_first() {
        let known = vec![
            host("outer", "10.0.0.1"),
            jumping("inner", "10.0.0.2", "outer"),
        ];
        let target = jumping("internal", "10.0.0.3", "inner");

        let chain = expand_chain(&target, &known).unwrap();
        assert_eq!(names(&chain), ["outer", "inner"]);
        // Flattened: the caller goes hop by hop and must not expand again.
        assert!(chain.iter().all(|h| h.proxy_jump.is_none()));
    }

    #[test]
    fn case_only_the_first_hop_of_a_list_expands_its_own_bastion() {
        // `ssh -J first,second` gets to `second` using the jump list given on the
        // command line, which takes precedence over the ProxyJump set for `second`.
        let known = vec![
            host("edge", "10.0.0.1"),
            host("first", "10.0.0.2"),
            jumping("second", "10.0.0.3", "edge"),
        ];
        let target = jumping("internal", "10.0.0.4", "first,second");
        assert_eq!(
            names(&expand_chain(&target, &known).unwrap()),
            ["first", "second"]
        );

        // …yet the bastion of the first hop still counts.
        let target = jumping("internal", "10.0.0.4", "second,first");
        assert_eq!(
            names(&expand_chain(&target, &known).unwrap()),
            ["edge", "second", "first"]
        );
    }

    #[test]
    fn case_bastion_named_twice_is_not_a_cycle() {
        // `edge` is a hop of the list and also the bastion of `inner`. By the time
        // it shows up again it is already connected — a repetition, and not a
        // loop to be refused. `ssh` gets to the final hop of a list last, so the
        // second mention stays in its position instead of being dropped.
        let known = vec![
            host("edge", "10.0.0.1"),
            jumping("inner", "10.0.0.2", "edge"),
        ];

        let target = jumping("internal", "10.0.0.3", "inner,edge");
        assert_eq!(
            names(&expand_chain(&target, &known).unwrap()),
            ["edge", "inner", "edge"]
        );

        let target = jumping("internal", "10.0.0.3", "edge,inner");
        assert_eq!(
            names(&expand_chain(&target, &known).unwrap()),
            ["edge", "inner"]
        );
    }

    #[test]
    fn case_self_referencing_jump_is_rejected() {
        let known = vec![jumping("loop", "10.0.0.1", "loop")];
        let target = jumping("internal", "10.0.0.2", "loop");
        let err = expand_chain(&target, &known).unwrap_err().to_string();
        assert!(err.contains("cycle"), "unexpected error: {err}");
    }

    #[test]
    fn verifies_two_aliases_for_one_bastion_are_rejected() {
        // One machine under two names: getting to it would need getting to it first.
        let known = vec![
            jumping("proxy-a", "10.0.0.1", "proxy-b"),
            host("proxy-b", "10.0.0.1"),
        ];
        let target = jumping("internal", "10.0.0.2", "proxy-a");
        assert!(expand_chain(&target, &known).is_err());
    }

    #[test]
    fn case_jump_back_to_the_target_is_rejected() {
        let known = vec![jumping("bastion", "10.0.0.1", "internal")];
        let target = jumping("internal", "10.0.0.2", "bastion");
        assert!(expand_chain(&target, &known).is_err());
    }

    #[test]
    fn case_hop_limit_is_the_boundary_it_claims() {
        let chain_of = |count: usize| {
            let hops: Vec<String> = (0..count).map(|i| format!("h{i}")).collect();
            let known: Vec<HostEntry> = hops
                .iter()
                .enumerate()
                .map(|(i, name)| host(name, &format!("10.0.0.{i}")))
                .collect();
            let target = jumping("internal", "10.1.0.1", &hops.join(","));
            expand_chain(&target, &known)
        };

        assert_eq!(chain_of(HOP_LIMIT).unwrap().len(), HOP_LIMIT);
        assert!(chain_of(HOP_LIMIT + 1).is_err());
    }

    #[test]
    fn case_deeply_nested_chain_is_rejected_before_it_recurses_away() {
        // Every entry jumps via the next one, so the traversal goes deeper without
        // ever adding to the chain — the depth limit is what must stop it.
        let known: Vec<HostEntry> = (0..HOP_LIMIT * 4)
            .map(|i| {
                jumping(
                    &format!("h{i}"),
                    &format!("10.0.0.{i}"),
                    &format!("h{}", i + 1),
                )
            })
            .collect();
        let target = jumping("internal", "10.1.0.1", "h0");

        // It must be the depth limit that stops it: the chain-length limit sees a
        // chain that is still empty at this depth.
        let err = expand_chain(&target, &known).unwrap_err().to_string();
        assert!(err.contains("nested deeper"), "unexpected error: {err}");
    }
}
