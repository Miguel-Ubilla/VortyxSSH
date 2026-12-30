use super::*;

#[test]
fn case_locked_key_stays_recognisable_through_a_jump_host() {
    let locked = anyhow::Error::from(NeedsPassphrase::new(
        String::from("/k/id"),
        "root@10.0.0.5:22",
    ));
    let hop = with_hop(locked, String::from("ProxyJump via 'bastion' failed"));
    assert_eq!(needs_passphrase(&hop), Some("/k/id"));
    assert_eq!(pending_login(&hop), Some("root@10.0.0.5:22"));
    assert!(!was_declined(&hop));
    assert_eq!(
        hop.to_string(),
        "ProxyJump via 'bastion' failed: SSH key requires a passphrase: /k/id"
    );
}

#[test]
fn case_missing_password_stays_recognisable_through_a_jump_host() {
    let missing = anyhow::Error::from(PasswordAbsent::new("root@10.0.0.5:22", "db"));
    let hop = with_hop(missing, String::from("connecting via 'bastion' failed"));
    assert_eq!(password_absent(&hop), Some("root@10.0.0.5:22"));
    assert_eq!(pending_login(&hop), Some("root@10.0.0.5:22"));
    assert!(!was_declined(&hop));
    // Frontends split at the first ':'; the reason has to appear ahead of it.
    assert!(!PasswordAbsent::new("k", "db").to_string().contains(':'));
}

#[test]
fn case_password_is_remembered_per_login_and_bastion() {
    let host = |name: &str, user: &str, hostname: &str| HostEntry {
        name: name.to_string(),
        user: user.to_string(),
        hostname: hostname.to_string(),
        ..HostEntry::default()
    };
    let db = host("db", "root", "10.0.0.5");
    let via_a = [host("a", "ops", "a.example.com")];
    let via_b = [host("b", "ops", "b.example.com")];
    assert_ne!(credential_key(&db, &via_a), credential_key(&db, &via_b));
    assert_ne!(credential_key(&db, &[]), credential_key(&db, &via_a));
    assert_ne!(
        credential_key(&db, &[]),
        credential_key(&host("db", "admin", "10.0.0.5"), &[])
    );
}

fn prompt(text: &str, echo: bool) -> russh::client::Prompt {
    russh::client::Prompt {
        prompt: text.to_string(),
        echo,
    }
}

#[test]
fn case_password_answers_one_hidden_prompt_only() {
    let (mut password, mut code) = (Some("secret"), false);
    let hidden = [prompt("Password: ", false)];
    assert_eq!(
        challenge_replies(&hidden, &mut password, &mut code),
        ["secret"]
    );
    // A second request (a retry) must not receive it again.
    assert_eq!(challenge_replies(&hidden, &mut password, &mut code), [""]);
    assert!(!code);
}

#[test]
fn verifies_other_prompts_are_answered_blank() {
    let (mut password, mut code) = (Some("secret"), false);
    assert!(challenge_replies(&[], &mut password, &mut code).is_empty());
    assert_eq!(
        challenge_replies(&[prompt("Username: ", true)], &mut password, &mut code),
        [""]
    );
    let two = [prompt("Password: ", false), prompt("Code: ", false)];
    assert_eq!(challenge_replies(&two, &mut password, &mut code), ["", ""]);
    assert_eq!(
        password,
        Some("secret"),
        "never spent on a prompt it did not answer"
    );
}

#[test]
fn case_code_prompt_never_gets_the_password() {
    for text in [
        "Verification code: ",
        "Enter PASSCODE:",
        "One-time password (OATH) for `root':",
        "Duo two-factor login",
        "PIN: ",
    ] {
        let (mut password, mut code) = (Some("secret"), false);
        assert_eq!(
            challenge_replies(&[prompt(text, false)], &mut password, &mut code),
            [""],
            "{text}"
        );
        assert!(code, "{text}");
    }
    // Prompts for passwords in other languages still receive it.
    for text in [
        "Password: ",
        "Passwort: ",
        "Contraseña: ",
        "(root@udm) Password:",
        "(vscode@gitcode) Password:",
        "Password for duo-admin@host:",
    ] {
        let (mut password, mut code) = (Some("secret"), false);
        assert_eq!(
            challenge_replies(&[prompt(text, false)], &mut password, &mut code),
            ["secret"],
            "{text}"
        );
    }
}

#[test]
fn case_locked_key_is_found_under_added_context() {
    let e = anyhow::Error::from(NeedsPassphrase::new(String::from("/k/id"), "k"))
        .context("SFTP SSH connect");
    assert_eq!(needs_passphrase(&e), Some("/k/id"));
}

// Certain agents sign with SHA-1 regardless of what is requested, so an RSA key that
// the server declined via the agent is still worth offering from its file.
#[tokio::test]
async fn case_only_a_non_rsa_key_refused_through_the_agent_is_skipped() {
    use russh::keys::ssh_key::LineEnding;
    let dir = tempfile::tempdir().expect("tempdir");
    let mut rng = russh::keys::key::safe_rng();
    let rsa = russh::keys::ssh_key::private::RsaKeypair::random(&mut rng, 2048).expect("rsa");
    let keys = [
        ("id_rsa", russh::keys::PrivateKey::from(rsa)),
        (
            "id_ed25519",
            russh::keys::PrivateKey::random(&mut rng, russh::keys::Algorithm::Ed25519)
                .expect("ed25519"),
        ),
    ];
    for (name, key) in &keys {
        let path = dir.path().join(name);
        key.write_openssh_file(&path, LineEnding::LF)
            .expect("write key");
        let path = path.to_string_lossy().into_owned();
        let turned_down = [key.public_key().clone()];
        let skipped = declined_earlier(&path, &turned_down).await;
        assert_eq!(skipped, *name == "id_ed25519", "{name}");
    }
}

#[test]
fn case_only_an_unreachable_host_hints_at_local_network_access() {
    use std::io::{Error, ErrorKind};

    let others = [
        Error::from(ErrorKind::ConnectionRefused),
        Error::from(ErrorKind::TimedOut),
        Error::from(ErrorKind::NetworkUnreachable),
    ];
    for e in others {
        assert_eq!(describe_io_error(&e), e.to_string());
    }
    let (_, link) = trust_handler(&HostEntry::default(), false);
    let refused = link.explain_connect_error(russh::Error::IO(ErrorKind::ConnectionRefused.into()));
    assert_eq!(
        format!("{refused:#}"),
        format!(
            "SSH connection failed: {}",
            Error::from(ErrorKind::ConnectionRefused)
        )
    );

    #[cfg(target_os = "macos")]
    {
        // EHOSTUNREACH, which is how a Local Network refusal is reported.
        let e = Error::from_raw_os_error(65);
        let message = describe_io_error(&e);
        assert!(
            message.starts_with("No route to host (os error 65); "),
            "{message}"
        );
        assert!(
            message.contains("Privacy & Security > Local Network"),
            "{message}"
        );
        assert!(message.contains("this app or its terminal"), "{message}");
        assert!(!message.contains(':'), "{message}");
        // EHOSTDOWN means that a host is switched off.
        let down = Error::from_raw_os_error(64);
        assert_eq!(describe_io_error(&down), down.to_string());
        // The dial of an SSH connection reports it as well, following the reason.
        let e = link.explain_connect_error(russh::Error::IO(e));
        assert_eq!(
            format!("{e:#}"),
            format!("SSH connection failed: {message}")
        );
    }
    #[cfg(not(target_os = "macos"))]
    {
        let e = Error::from(ErrorKind::HostUnreachable);
        assert_eq!(describe_io_error(&e), e.to_string());
    }
}

#[test]
fn case_missing_algorithm_is_named_with_the_offer() {
    let offer = [String::from("aes128-gcm@openssh.com")];
    assert_eq!(
        no_shared_algorithm(&russh::AlgorithmKind::Cipher, &offer),
        "SSH connection failed: no common cipher; the server offers aes128-gcm@openssh.com"
    );
    assert_eq!(
        no_shared_algorithm(&russh::AlgorithmKind::Mac, &[]),
        "SSH connection failed: no common MAC"
    );
}

#[test]
fn case_only_servers_before_rsa_sha2_sign_with_sha1() {
    for old in [
        "SSH-2.0-OpenSSH_5.3",
        "SSH-2.0-OpenSSH_6.6.1p1 Ubuntu-2ubuntu2",
        "SSH-2.0-OpenSSH_7.1",
        "SSH-2.0-dropbear_2019.78",
    ] {
        assert_eq!(rsa_policy_for(old.as_bytes()), RsaSigPolicy::Sha1, "{old}");
    }
    for new in [
        "SSH-2.0-OpenSSH_7.2",
        "SSH-2.0-OpenSSH_7.5",
        "SSH-2.0-OpenSSH_10.2p1 Ubuntu-2ubuntu3.6",
        "SSH-2.0-dropbear_2020.79",
        "SSH-2.0-Go",
        "SSH-2.0-OpenSSH_for_Windows_9.5",
        "garbage",
    ] {
        assert_eq!(
            rsa_policy_for(new.as_bytes()),
            RsaSigPolicy::AsListed,
            "{new}"
        );
    }
    assert_eq!(
        rsa_policy_for(b"SSH-2.0-OpenSSH_7.4p1 Debian-10+deb9u7"),
        RsaSigPolicy::Sha2Unlisted
    );
}

#[test]
fn case_quoted_offer_is_cleaned_and_bounded() {
    let offer = [
        "ecdh-sha2-nistp256",
        "ext-info-s",
        "kex-strict-s-v00@openssh.com",
        "odd\u{1b}[2J: name\n",
    ]
    .map(String::from);
    let message = no_shared_algorithm(&russh::AlgorithmKind::Kex, &offer);
    assert_eq!(
        message,
        "SSH connection failed: no common key exchange method; \
         the server offers ecdh-sha2-nistp256, odd2Jname"
    );

    let long = vec!["x".repeat(100); 10];
    let message = no_shared_algorithm(&russh::AlgorithmKind::Key, &long);
    assert!(message.len() < 100 + OFFER_CAP, "{message}");
    assert!(message.ends_with(", ..."), "{message}");
    assert_eq!(message.matches(':').count(), 1, "{message}");

    let huge = [String::from("y").repeat(10_000)];
    let message = no_shared_algorithm(&russh::AlgorithmKind::Key, &huge);
    assert!(message.len() < 100 + OFFER_CAP, "{message}");
}
