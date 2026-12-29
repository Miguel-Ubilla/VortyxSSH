use super::*;
use vortyx_engine::config::prefs::UpdatePrefs;
use vortyx_engine::config::recipes::{Recipe, RecipeScope};
use vortyx_engine::notices::{
    DetectedKind, FoundService, HostSample, Reading, ServiceStat, TopProcess,
};
use vortyx_engine::releases::ReleaseNotice;
use vortyx_engine::ssh::entry::{EntryOrigin, HostEntry, LinkState};
use vortyx_engine::ssh::files::DirItem;
use vortyx_engine::ssh::forwarding::ForwardState;
use vortyx_engine::ssh::provision::ProvisionStage;

fn host_with_secret() -> HostEntry {
    HostEntry {
        name: "web-prod-1".to_string(),
        hostname: "10.0.0.1".to_string(),
        user: "deploy".to_string(),
        port: 2222,
        identity_file: Some("/home/me/.ssh/id_ed25519".to_string()),
        password: Some("s3cr3t-p4ss".to_string()),
        tags: vec!["prod".to_string()],
        notes: Some("primary".to_string()),
        source: EntryOrigin::Manual,
        password_auth_disabled: Some(true),
        ..HostEntry::default()
    }
}

#[test]
fn host_payload_never_serialises_a_password_or_key() {
    let payload = HostPayload::from(&host_with_secret());
    let json = serde_json::to_string(&payload).expect("serialise HostPayload");
    // Neither the secret field nor its value may appear in the wire form.
    // (`passwordAuthDisabled` is just a public boolean flag, not the password.)
    assert!(
        !json.contains(r#""password""#),
        "password field leaked: {json}"
    );
    assert!(!json.contains("s3cr3t"), "password value leaked: {json}");
    assert!(!json.contains("identityFile"), "key field leaked: {json}");
    assert!(!json.contains("id_ed25519"), "key path leaked: {json}");
}

#[test]
fn host_payload_maps_public_fields() {
    let payload = HostPayload::from(&host_with_secret());
    assert_eq!(payload.name, "web-prod-1");
    assert_eq!(payload.hostname, "10.0.0.1");
    assert_eq!(payload.user, "deploy");
    assert_eq!(payload.port, 2222);
    assert_eq!(payload.tags, vec!["prod".to_string()]);
    assert_eq!(payload.notes.as_deref(), Some("primary"));
    assert!(matches!(payload.source, OriginPayload::Manual));
    // `hasKey` is computed from the identity file, which itself never leaves the backend.
    assert!(payload.has_key);
    assert_eq!(payload.password_auth_disabled, Some(true));
}

#[test]
fn host_payload_has_key_is_false_without_identity_file() {
    let host = HostEntry {
        identity_file: None,
        ..HostEntry::default()
    };
    assert!(!HostPayload::from(&host).has_key);
}

fn complete_draft() -> HostDraftPayload {
    HostDraftPayload {
        name: "web-prod-1".to_string(),
        hostname: "10.0.0.1".to_string(),
        user: "deploy".to_string(),
        port: 2222,
        identity_file: Some("/home/me/.ssh/id_ed25519".to_string()),
        password: Some("s3cr3t-p4ss".to_string()),
        proxy_jump: Some("bastion".to_string()),
        tags: vec!["prod".to_string()],
        notes: Some("primary".to_string()),
        icon: None,
        monitoring: None,
        monitor_port: None,
        local_forwards: vec![],
        tunnel_autostart: false,
        forward_agent: false,
    }
}

#[test]
fn verifies_host_input_maps_to_a_manual_host() {
    // The form creates manual entries only — editing an import yields a manual
    // copy — hence `source` is forced no matter what the input says.
    let host = HostEntry::from(complete_draft());
    assert_eq!(host.name, "web-prod-1");
    assert_eq!(host.hostname, "10.0.0.1");
    assert_eq!(host.user, "deploy");
    assert_eq!(host.port, 2222);
    assert_eq!(
        host.identity_file.as_deref(),
        Some("/home/me/.ssh/id_ed25519")
    );
    assert_eq!(host.proxy_jump.as_deref(), Some("bastion"));
    assert_eq!(host.tags, vec!["prod".to_string()]);
    assert_eq!(host.notes.as_deref(), Some("primary"));
    assert_eq!(host.source, EntryOrigin::Manual);
    // The form must never set key-setup metadata or the rename origin.
    assert!(host.original_ssh_host.is_none());
    assert!(host.key_setup_date.is_none());
    assert!(host.password_auth_disabled.is_none());
}

#[test]
fn verifies_host_input_keeps_the_password_backend_side() {
    // The password travels inbound into the backend `HostEntry`, and the outbound
    // `HostPayload` then has to omit it: the webview never receives it.
    let host = HostEntry::from(complete_draft());
    assert_eq!(host.password.as_deref(), Some("s3cr3t-p4ss"));
    let json = serde_json::to_string(&HostPayload::from(&host)).expect("serialise HostPayload");
    assert!(!json.contains("password"), "password leaked: {json}");
    assert!(!json.contains("s3cr3t"), "password value leaked: {json}");
}

#[test]
fn verifies_host_input_collapses_blank_optionals_to_none() {
    // An empty identity path must not count as `hasKey`; an empty password/proxy/
    // notes must not end up stored as an empty string.
    let host = HostEntry::from(HostDraftPayload {
        name: "h".to_string(),
        hostname: "example.com".to_string(),
        user: "root".to_string(),
        port: 22,
        identity_file: Some(String::new()),
        password: Some(String::new()),
        proxy_jump: Some(String::new()),
        tags: vec![],
        notes: Some(String::new()),
        icon: Some(String::new()),
        monitoring: None,
        monitor_port: None,
        local_forwards: vec![],
        tunnel_autostart: false,
        forward_agent: false,
    });
    assert!(host.identity_file.is_none());
    assert!(host.password.is_none());
    assert!(host.proxy_jump.is_none());
    assert!(host.notes.is_none());
    assert!(host.icon.is_none());
    assert!(!HostPayload::from(&host).has_key);
}

#[test]
fn verifies_icon_validation_accepts_only_a_small_png_data_uri() {
    assert!(validate_icon(None).is_ok());
    assert!(validate_icon(Some("")).is_ok());
    assert!(validate_icon(Some("data:image/png;base64,iVBORw0KGgo=")).is_ok());
    assert!(validate_icon(Some("data:image/svg+xml;base64,PHN2Zz4=")).is_err());
    assert!(validate_icon(Some("https://example.com/a.png")).is_err());
    assert!(validate_icon(Some("data:image/png;base64,")).is_err());
    assert!(validate_icon(Some("data:image/png;base64,\"onerror=x")).is_err());
    let huge = format!("data:image/png;base64,{}", "A".repeat(200_000));
    assert!(validate_icon(Some(&huge)).is_err());
}

#[test]
fn verifies_icon_crosses_both_ways() {
    let mut input = complete_draft();
    input.icon = Some("data:image/png;base64,iVBORw0KGgo=".to_string());
    let host = HostEntry::from(input);
    assert_eq!(
        HostPayload::from(&host).icon.as_deref(),
        Some("data:image/png;base64,iVBORw0KGgo=")
    );
}

#[test]
fn connection_status_payload_maps_every_variant() {
    assert!(matches!(
        LinkStatePayload::from(&LinkState::Untested),
        LinkStatePayload::Unknown
    ));
    assert!(matches!(
        LinkStatePayload::from(&LinkState::Dialing),
        LinkStatePayload::Connecting
    ));
    assert!(matches!(
        LinkStatePayload::from(&LinkState::Online),
        LinkStatePayload::Connected
    ));
    let failed = LinkStatePayload::from(&LinkState::Down("boom".to_string()));
    match failed {
        LinkStatePayload::Failed { message } => assert_eq!(message, "boom"),
        other => panic!("expected Failed, got {other:?}"),
    }
}

#[test]
fn connection_status_payload_tags_on_kind() {
    let json = serde_json::to_string(&LinkStatePayload::from(&LinkState::Down(
        "down".to_string(),
    )))
    .expect("serialise status");
    assert_eq!(json, r#"{"kind":"failed","message":"down"}"#);
    let connected = serde_json::to_string(&LinkStatePayload::Connected).unwrap();
    assert_eq!(connected, r#"{"kind":"connected"}"#);
}

#[test]
fn metrics_payload_passes_none_through() {
    let payload = HostSamplePayload::from(&HostSample::default());
    assert!(payload.cpu_percent.is_none());
    assert!(payload.ram_percent.is_none());
    assert!(payload.disk_percent.is_none());
    assert!(payload.uptime.is_none());
    assert!(payload.load_avg.is_none());
    assert!(payload.os_info.is_none());
    assert!(payload.top_processes.is_empty());
    // A sample that was just stamped has an age of zero.
    assert_eq!(payload.age_seconds, 0);
}

#[test]
fn metrics_payload_maps_populated_fields() {
    let metrics = HostSample {
        cpu_percent: Some(42.5),
        ram_percent: Some(70.0),
        disk_percent: Some(12.0),
        uptime: Some("3 days".to_string()),
        load_avg: Some("0.5 0.4 0.3".to_string()),
        os_info: Some("Ubuntu 22.04".to_string()),
        top_processes: Some(vec![TopProcess {
            name: "postgres".to_string(),
            cpu_percent: 30.0,
            mem_percent: 15.0,
        }]),
        ..HostSample::default()
    };
    let payload = HostSamplePayload::from(&metrics);
    assert_eq!(payload.cpu_percent, Some(42.5));
    assert_eq!(payload.ram_percent, Some(70.0));
    assert_eq!(payload.disk_percent, Some(12.0));
    assert_eq!(payload.uptime.as_deref(), Some("3 days"));
    assert_eq!(payload.os_info.as_deref(), Some("Ubuntu 22.04"));
    assert_eq!(payload.top_processes.len(), 1);
    assert_eq!(payload.top_processes[0].name, "postgres");
    assert_eq!(payload.top_processes[0].cpu_percent, 30.0);
    assert_eq!(payload.top_processes[0].mem_percent, 15.0);
}

fn metric(name: &str, value: i64) -> ServiceStat {
    ServiceStat {
        name: name.to_string(),
        value: Reading::Integer(value),
    }
}

#[test]
fn service_kind_payload_uses_lowercase_wire_names() {
    // The frontend branches on these exact strings.
    let names = [
        (DetectedKind::Docker, r#""docker""#),
        (DetectedKind::Nginx, r#""nginx""#),
        (DetectedKind::PostgreSQL, r#""postgresql""#),
        (DetectedKind::Redis, r#""redis""#),
        (DetectedKind::NodeJS, r#""nodejs""#),
    ];
    for (kind, wire) in names {
        let json = serde_json::to_string(&ServiceTypePayload::from(&kind)).expect("serialise kind");
        assert_eq!(json, wire, "kind {kind:?} must map to {wire}");
    }
}

#[test]
fn service_payload_maps_kind_and_integer_metrics() {
    let service = FoundService {
        kind: DetectedKind::Docker,
        metrics: vec![
            metric("containers_running", 4),
            metric("containers_stopped", 1),
        ],
    };
    let payload = FoundServicePayload::from(&service);
    assert!(matches!(payload.kind, ServiceTypePayload::Docker));
    assert_eq!(payload.metrics.len(), 2);
    assert_eq!(payload.metrics[0].name, "containers_running");
    assert_eq!(payload.metrics[0].value, 4);
    assert_eq!(payload.metrics[1].name, "containers_stopped");
    assert_eq!(payload.metrics[1].value, 1);
}

#[test]
fn service_payload_keeps_an_empty_metric_list() {
    let payload = FoundServicePayload::from(&FoundService {
        kind: DetectedKind::Nginx,
        metrics: vec![],
    });
    assert!(matches!(payload.kind, ServiceTypePayload::Nginx));
    assert!(payload.metrics.is_empty());
}

fn complete_recipe() -> Recipe {
    Recipe {
        name: "restart-svc".to_string(),
        command: "systemctl restart {{service}}".to_string(),
        scope: RecipeScope::Host,
        host: Some("web-1".to_string()),
        tags: Some(vec!["ops".to_string()]),
        params: Some(vec!["service".to_string()]),
    }
}

#[test]
fn snippet_payload_maps_every_field() {
    let payload = RecipePayload::from(&complete_recipe());
    assert_eq!(payload.name, "restart-svc");
    assert_eq!(payload.command, "systemctl restart {{service}}");
    assert_eq!(payload.scope, RecipeScopePayload::Host);
    assert_eq!(payload.host.as_deref(), Some("web-1"));
    assert_eq!(payload.tags, Some(vec!["ops".to_string()]));
    assert_eq!(payload.params, Some(vec!["service".to_string()]));
}

#[test]
fn snippet_scope_payload_uses_lowercase_wire_names() {
    // The frontend branches on these exact strings.
    let global = serde_json::to_string(&RecipeScopePayload::Global).unwrap();
    assert_eq!(global, r#""global""#);
    let host = serde_json::to_string(&RecipeScopePayload::Host).unwrap();
    assert_eq!(host, r#""host""#);
}

#[test]
fn snippet_payload_omits_absent_optionals_on_the_wire() {
    let payload = RecipePayload::from(&Recipe {
        name: "ls".to_string(),
        command: "ls -la".to_string(),
        scope: RecipeScope::Global,
        host: None,
        tags: None,
        params: None,
    });
    let json = serde_json::to_string(&payload).unwrap();
    assert_eq!(json, r#"{"name":"ls","command":"ls -la","scope":"global"}"#);
}

#[test]
fn snippet_payload_round_trips_through_snippet() {
    let original = complete_recipe();
    let back: Recipe = RecipePayload::from(&original).into();
    assert_eq!(back.name, original.name);
    assert_eq!(back.command, original.command);
    assert_eq!(back.scope, original.scope);
    assert_eq!(back.host, original.host);
    assert_eq!(back.tags, original.tags);
    assert_eq!(back.params, original.params);
}

#[test]
fn snippet_payload_deserialises_a_sparse_inbound_payload() {
    // A bare-minimum save_snippet payload: absent optionals -> None.
    let payload: RecipePayload =
        serde_json::from_str(r#"{"name":"pwd","command":"pwd","scope":"global"}"#).unwrap();
    assert_eq!(payload.scope, RecipeScopePayload::Global);
    assert!(payload.host.is_none());
    assert!(payload.tags.is_none());
    assert!(payload.params.is_none());
}

#[test]
fn file_entry_payload_maps_a_file_and_a_directory() {
    let file = DirItem {
        name: "config.toml".to_string(),
        path: "/etc/vortyx-desktop/config.toml".to_string(),
        size: 4096,
        is_dir: false,
        modified: Some(1_700_000_000),
    };
    let payload = DirItemPayload::from(&file);
    assert_eq!(payload.name, "config.toml");
    assert_eq!(payload.path, "/etc/vortyx-desktop/config.toml");
    assert_eq!(payload.size, 4096);
    assert!(!payload.is_dir);
    assert_eq!(payload.modified, Some(1_700_000_000));

    let dir = DirItem {
        name: "..".to_string(),
        path: "/etc".to_string(),
        size: 0,
        is_dir: true,
        modified: None,
    };
    let payload = DirItemPayload::from(&dir);
    assert!(payload.is_dir);
    assert_eq!(payload.size, 0);
    assert!(payload.modified.is_none());
}

#[test]
fn file_entry_payload_uses_camel_case_is_dir_on_the_wire() {
    // The frontend reads `isDir`; if the snake-case name leaked, every
    // entry would silently be rendered as a file.
    let json = serde_json::to_string(&DirItemPayload::from(&DirItem {
        name: "srv".to_string(),
        path: "/srv".to_string(),
        size: 0,
        is_dir: true,
        modified: Some(1_700_000_000),
    }))
    .expect("serialise DirItemPayload");
    assert_eq!(
        json,
        r#"{"name":"srv","path":"/srv","size":0,"isDir":true,"modified":1700000000}"#
    );
}

#[test]
fn update_info_payload_maps_from_core_and_omits_notes() {
    let info = ReleaseNotice {
        current: "1.0.0".to_string(),
        latest: "1.2.0".to_string(),
        tag: "v1.2.0".to_string(),
    };
    let payload = ReleaseNoticePayload::from(&info);
    // `version` holds the latest release, and `url` the release page from the core.
    assert_eq!(payload.version, "1.2.0");
    assert_eq!(payload.tag, "v1.2.0");
    assert_eq!(payload.url, info.page_url());
    // No release-notes field gets made up.
    let json = serde_json::to_string(&payload).expect("serialise ReleaseNoticePayload");
    assert!(!json.contains("notes"), "invented a notes field: {json}");
}

#[test]
fn update_config_payload_round_trips_through_core() {
    // These are edited on the settings screen and persisted by `store_update_prefs`; the
    // round-trip has to lose nothing ( test obligation).
    let core = UpdatePrefs {
        check_on_startup: false,
        skip_version: "1.2.3".to_string(),
    };
    let payload = UpdatePrefsPayload::from(&core);
    assert!(!payload.check_on_startup);
    assert_eq!(payload.skip_version, "1.2.3");
    let json = serde_json::to_string(&payload).expect("serialise UpdatePrefsPayload");
    assert_eq!(json, r#"{"checkOnStartup":false,"skipVersion":"1.2.3"}"#);

    let back: UpdatePrefs = payload.into();
    assert!(!back.check_on_startup);
    assert_eq!(back.skip_version, "1.2.3");
}

#[test]
fn key_setup_step_payload_maps_index_total_and_label() {
    // The progress view takes a 1-based `index` out of `byte_total` together with the
    // label from the core. The first and last steps fix the discriminant range.
    let payload = ProvisionStagePayload::from(ProvisionStage::VerifyKeyAuth);
    assert_eq!(payload.index, 3);
    assert_eq!(payload.total, 6);
    assert_eq!(payload.description, "Verifying key authentication");
    assert_eq!(
        ProvisionStagePayload::from(ProvisionStage::GenerateKey).index,
        1
    );
    assert_eq!(
        ProvisionStagePayload::from(ProvisionStage::FinalCheck).index,
        6
    );
}

#[test]
fn key_setup_step_payload_uses_camel_case_wire_names() {
    // `index`/`byte_total`/`caption` are what the frontend reads.
    let json = serde_json::to_string(&ProvisionStagePayload::from(ProvisionStage::CopyPublicKey))
        .expect("serialise ProvisionStagePayload");
    assert_eq!(
        json,
        r#"{"index":2,"total":6,"description":"Copying public key to server"}"#
    );
}

#[test]
fn transfer_progress_payload_carries_session_transfer_and_byte_counts() {
    let json = serde_json::to_string(&TransferTickPayload {
        session_id: 3,
        transfer_id: 7,
        done: 512,
        total: 2048,
    })
    .expect("serialise TransferTickPayload");
    assert_eq!(
        json,
        r#"{"sessionId":3,"transferId":7,"done":512,"total":2048}"#
    );
}

fn rule(bind: Option<&str>, port: u16, host: &str, hostport: u16) -> ForwardRulePayload {
    ForwardRulePayload {
        bind_address: bind.map(str::to_string),
        bind_port: port,
        remote_host: host.to_string(),
        remote_port: hostport,
    }
}

#[test]
fn host_payload_carries_forwards_and_autostart_but_still_no_secret() {
    let mut host = host_with_secret();
    host.local_forwards = vec![
        "9443:127.0.0.1:9443".parse().expect("rule"),
        "[::1]:8080:db:5432".parse().expect("rule"),
    ];
    host.tunnel_autostart = true;
    let json = serde_json::to_value(HostPayload::from(&host)).expect("serialise HostPayload");
    assert_eq!(
        json["localForwards"],
        serde_json::json!([
            {"bindPort": 9443, "remoteHost": "127.0.0.1", "remotePort": 9443},
            {"bindAddress": "::1", "bindPort": 8080, "remoteHost": "db", "remotePort": 5432},
        ])
    );
    assert_eq!(json["tunnelAutostart"], true);
    let text = json.to_string();
    assert!(
        !text.contains("s3cr3t") && !text.contains("id_ed25519"),
        "{text}"
    );
}

#[test]
fn verifies_host_input_forwards_reach_the_saved_host() {
    let mut input = complete_draft();
    input.local_forwards = vec![rule(None, 5432, "localhost", 5432)];
    input.tunnel_autostart = true;
    let host = HostEntry::from(input);
    assert_eq!(host.local_forwards[0].to_string(), "5432:localhost:5432");
    assert!(host.tunnel_autostart);
}

#[test]
fn verifies_forward_agent_crosses_both_ways() {
    let mut input = complete_draft();
    input.forward_agent = true;
    let host = HostEntry::from(input);
    assert!(host.forward_agent);
    let json = serde_json::to_value(HostPayload::from(&host)).expect("serialise HostPayload");
    assert_eq!(json["forwardAgent"], true);
}

#[test]
fn verifies_check_forwards_keeps_only_rules_hosts_toml_reads_back() {
    assert!(
        validate_rules(&[
            rule(None, 9443, "127.0.0.1", 9443),
            rule(Some("::1"), 8080, "fe80::1", 80),
            rule(Some("*"), 8080, "web", 80),
            rule(Some("0.0.0.0"), 8080, "web", 80),
        ])
        .is_ok()
    );
    for bad in [
        rule(None, 0, "web", 80),
        rule(None, 8080, "web", 0),
        rule(None, 8080, "", 80),
        rule(None, 8080, "[web", 80),
    ] {
        assert!(
            validate_rules(std::slice::from_ref(&bad)).is_err(),
            "{bad:?}"
        );
    }
}

#[test]
fn verifies_tunnel_status_is_tagged_on_kind() {
    let wire = |status: ForwardState| {
        serde_json::to_value(ForwardStatePayload::from(&status)).expect("serialise")
    };
    assert_eq!(wire(ForwardState::Up), serde_json::json!({"kind": "up"}));
    assert_eq!(
        wire(ForwardState::Connecting),
        serde_json::json!({"kind": "connecting"})
    );
    assert_eq!(
        wire(ForwardState::Stopped),
        serde_json::json!({"kind": "stopped"})
    );
    assert_eq!(
        wire(ForwardState::Retrying(String::from("connection lost"))),
        serde_json::json!({"kind": "retrying", "message": "connection lost"})
    );
    assert_eq!(
        wire(ForwardState::Failed(String::from("port 80 in use"))),
        serde_json::json!({"kind": "failed", "message": "port 80 in use"})
    );
}
