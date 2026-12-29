//! Integration tests on how the SSH config parser handles `Include`.
//!
//! Unit tests beside the implementation cover the parsing rules themselves.
//! These require an actual directory tree on disk, which is why they are placed here.

use std::fs;
use std::path::Path;

use vortyx_engine::config::openssh_config::read_config_file;

/// The layout taken from the field report: a top-level config together with a `conf.d` split.
fn write_fixture(root: &Path) -> std::path::PathBuf {
    let ssh = root.join(".ssh");
    let conf_d = ssh.join("conf.d");
    fs::create_dir_all(&conf_d).expect("create fixture tree");

    fs::write(
        conf_d.join("10-vps.conf"),
        "Host vps\n    HostName 1.2.3.4\n    User root\n",
    )
    .expect("write 10-vps.conf");
    fs::write(
        conf_d.join("20-work-test.conf"),
        "Host work-test\n    HostName 10.0.0.2\n",
    )
    .expect("write 20-work-test.conf");
    fs::write(
        conf_d.join("30-work-stage.conf"),
        "Host work-stage\n    HostName 10.0.0.3\n",
    )
    .expect("write 30-work-stage.conf");

    ssh.join("config")
}

/// Writes `body`, followed by the direct host that all cases share, then parses the outcome.
/// The fixture tree has to exist beforehand.
fn hosts_for(root: &Path, body: &str) -> Vec<String> {
    let config = root.join(".ssh").join("config");
    fs::write(
        &config,
        format!("{body}\n\nHost local-direct\n    HostName 127.0.0.1\n"),
    )
    .expect("write config");

    read_config_file(&config)
        .expect("parse config")
        .into_iter()
        .map(|h| h.name)
        .collect()
}

#[test]
fn verifies_relative_include_resolves_against_the_config_directory() {
    let tmp = tempfile::tempdir().expect("tempdir");
    write_fixture(tmp.path());
    let names = hosts_for(tmp.path(), "Include conf.d/*.conf");

    assert_eq!(names, ["vps", "work-test", "work-stage", "local-direct"]);
}

/// The bug that justifies this file: a relative `Include` was resolved against the
/// directory where the app happened to be launched, so a GUI started from
/// Finder (working directory `/`) never found any of the included hosts.
#[test]
fn case_relative_include_ignores_the_process_working_directory() {
    let tmp = tempfile::tempdir().expect("tempdir");
    write_fixture(tmp.path());

    // A decoy tree, which a lookup based on the working directory would find instead.
    let decoy = tempfile::tempdir().expect("tempdir");
    fs::create_dir_all(decoy.path().join("conf.d")).expect("create decoy tree");
    fs::write(
        decoy.path().join("conf.d").join("99-decoy.conf"),
        "Host decoy
    HostName 6.6.6.6
",
    )
    .expect("write decoy");

    // Put it back on exit even when the parse panics: the working directory is
    // global to the process and the decoy gets deleted once this test finishes.
    struct RestoreCwd(std::path::PathBuf);
    impl Drop for RestoreCwd {
        fn drop(&mut self) {
            let _ = std::env::set_current_dir(&self.0);
        }
    }
    let guard = RestoreCwd(std::env::current_dir().expect("read working directory"));
    std::env::set_current_dir(decoy.path()).expect("enter decoy directory");
    let names = hosts_for(tmp.path(), "Include conf.d/*.conf");
    drop(guard);

    assert_eq!(names, ["vps", "work-test", "work-stage", "local-direct"]);
}

#[test]
fn verifies_absolute_and_glob7_include_patterns_resolve() {
    let tmp = tempfile::tempdir().expect("tempdir");
    write_fixture(tmp.path());
    let conf_d = tmp.path().join(".ssh").join("conf.d");

    let cases = [
        format!("Include {}/*.conf", conf_d.display()),
        "Include conf.d/?0-*.conf".to_string(),
        "Include conf.d/[123]0-*.conf".to_string(),
        "Include con*/*.conf".to_string(),
    ];
    for body in cases {
        let names = hosts_for(tmp.path(), &body);
        assert_eq!(
            names,
            ["vps", "work-test", "work-stage", "local-direct"],
            "pattern did not match: {body}"
        );
    }
}

/// A home directory that contains a glob metacharacter must not be handled as a
/// pattern: the base is a genuine path, and only the `Include` value is a pattern.
#[test]
fn case_base_directory_containing_glob_metacharacters_still_resolves() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let awkward = tmp.path().join("us[er]");
    fs::create_dir_all(&awkward).expect("create awkward base");
    write_fixture(&awkward);

    let names = hosts_for(&awkward, "Include conf.d/*.conf");

    assert_eq!(names, ["vps", "work-test", "work-stage", "local-direct"]);
}

#[test]
fn case_second_wildcard_in_one_filename_matches() {
    let tmp = tempfile::tempdir().expect("tempdir");
    write_fixture(tmp.path());
    let names = hosts_for(tmp.path(), "Include conf.d/*-work-*.conf");

    assert_eq!(names, ["work-test", "work-stage", "local-direct"]);
}

#[test]
fn verifies_several_pathnames_on_one_include_line_are_all_read() {
    let tmp = tempfile::tempdir().expect("tempdir");
    write_fixture(tmp.path());
    let names = hosts_for(
        tmp.path(),
        "Include conf.d/10-vps.conf conf.d/20-work-test.conf",
    );

    assert_eq!(names, ["vps", "work-test", "local-direct"]);
}

#[test]
fn case_quoted_pathname_keeps_its_spaces() {
    let tmp = tempfile::tempdir().expect("tempdir");
    write_fixture(tmp.path());
    fs::write(
        tmp.path()
            .join(".ssh")
            .join("conf.d")
            .join("with space.conf"),
        "Host spaced\n    HostName 10.0.0.4\n",
    )
    .expect("write fixture");

    let names = hosts_for(tmp.path(), "Include \"conf.d/with space.conf\"");

    assert_eq!(names, ["spaced", "local-direct"]);
}

#[test]
fn case_include_inside_a_host_block_keeps_the_enclosing_host() {
    let tmp = tempfile::tempdir().expect("tempdir");
    write_fixture(tmp.path());
    let config = tmp.path().join(".ssh").join("config");
    fs::write(
        &config,
        "Host gate\n    Include conf.d/10-vps.conf\n    HostName 10.0.0.9\n    User ops\n",
    )
    .expect("write config");

    let hosts = read_config_file(&config).expect("parse config");
    let gate = hosts
        .iter()
        .find(|h| h.name == "gate")
        .expect("enclosing host survives the Include");

    assert_eq!(gate.hostname, "10.0.0.9");
    assert_eq!(gate.user, "ops");
    assert!(hosts.iter().any(|h| h.name == "vps"));
}

#[test]
fn case_include_that_matches_nothing_is_a_no_op() {
    let tmp = tempfile::tempdir().expect("tempdir");
    write_fixture(tmp.path());

    for body in ["Include conf.d/nope*.conf", "Include conf.d/absent.conf"] {
        assert_eq!(hosts_for(tmp.path(), body), ["local-direct"]);
    }
}

#[test]
fn case_directory_matching_the_pattern_is_skipped() {
    let tmp = tempfile::tempdir().expect("tempdir");
    write_fixture(tmp.path());
    fs::create_dir_all(tmp.path().join(".ssh").join("conf.d").join("40-dir.conf"))
        .expect("create decoy directory");

    let names = hosts_for(tmp.path(), "Include conf.d/*.conf");

    assert_eq!(names, ["vps", "work-test", "work-stage", "local-direct"]);
}

#[test]
fn case_nested_relative_include_resolves_against_the_same_base() {
    let tmp = tempfile::tempdir().expect("tempdir");
    write_fixture(tmp.path());
    let conf_d = tmp.path().join(".ssh").join("conf.d");
    fs::write(
        conf_d.join("10-vps.conf"),
        "Host vps\n    HostName 1.2.3.4\nInclude conf.d/40-deep.conf\n",
    )
    .expect("write 10-vps.conf");
    fs::write(
        conf_d.join("40-deep.conf"),
        "Host deep\n    HostName 10.0.0.5\n",
    )
    .expect("write 40-deep.conf");

    let names = hosts_for(tmp.path(), "Include conf.d/10-vps.conf");

    assert_eq!(names, ["vps", "deep", "local-direct"]);
}

#[test]
fn case_include_cycle_terminates() {
    let tmp = tempfile::tempdir().expect("tempdir");
    write_fixture(tmp.path());
    let conf_d = tmp.path().join(".ssh").join("conf.d");
    fs::write(
        conf_d.join("a.conf"),
        "Host a\n    HostName 10.0.0.6\nInclude conf.d/b.conf\n",
    )
    .expect("write a.conf");
    fs::write(
        conf_d.join("b.conf"),
        "Host b\n    HostName 10.0.0.7\nInclude conf.d/a.conf\n",
    )
    .expect("write b.conf");

    let names = hosts_for(tmp.path(), "Include conf.d/a.conf");

    assert_eq!(names, ["a", "b", "local-direct"]);
}

/// ssh(1) reads an included file where it stands, so a general `ForwardAgent no` placed before
/// the `Include` still prevails over a `yes` in a host that the file brings in — and one inside
/// the included file prevails over a host that comes after it.
#[test]
fn case_general_forward_agent_no_reaches_across_include() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let ssh = tmp.path().join(".ssh");
    fs::create_dir_all(&ssh).expect("create .ssh");
    fs::write(ssh.join("hosts.conf"), "Host web\n    ForwardAgent yes\n").expect("write");
    fs::write(ssh.join("defaults.conf"), "Host *\n    ForwardAgent no\n").expect("write");

    let config = ssh.join("config");
    fs::write(&config, "ForwardAgent no\nInclude hosts.conf\n").expect("write config");
    let hosts = read_config_file(&config).expect("parse config");
    assert!(
        !hosts[0].forward_agent,
        "the global no was lost across Include"
    );

    fs::write(
        &config,
        "Include defaults.conf\nHost db\n    ForwardAgent yes\n",
    )
    .expect("write config");
    let hosts = read_config_file(&config).expect("parse config");
    assert!(!hosts[0].forward_agent, "the included no was lost");
}
