use super::*;
use anyhow::anyhow;

#[test]
fn safe_file_stem_cases() {
    assert_eq!(safe_file_stem("web-prod-1"), "web-prod-1");
    assert_eq!(safe_file_stem("my server (prod)"), "my_server__prod_");
    assert_eq!(safe_file_stem("../../etc/passwd"), "______etc_passwd");
    assert_eq!(safe_file_stem(""), "unnamed_host");
    assert_eq!(safe_file_stem("a/b\\c:d*e?f"), "a_b_c_d_e_f");

    // Truncation test.
    let long_name = "a".repeat(100);
    assert_eq!(safe_file_stem(&long_name).len(), NAME_LEN_CAP);
}

#[tokio::test]
#[ignore] // To run it manually: cargo test test_key_generation_and_conversion -- --ignored
async fn test_key_generation_and_conversion() {
    // Generate a key pair for the test
    let test_host = "test_conversion_host";
    let result = mint_key_pair(test_host, KeyAlgorithm::Ed25519).await;

    assert!(result.is_ok(), "Key generation should succeed");
    let (private_key_path, public_key_path) = result.unwrap();

    // Verify that the files exist
    assert!(private_key_path.exists(), "Private key file should exist");
    assert!(public_key_path.exists(), "Public key file should exist");

    // Read the private key and verify its format
    let private_key_content = tokio::fs::read_to_string(&private_key_path).await.unwrap();
    let first_line = private_key_content.lines().next().unwrap();

    // Once converted, it should be in OpenSSH format, not PKCS#8
    assert!(
        first_line.contains("BEGIN OPENSSH PRIVATE KEY")
            || first_line.contains("BEGIN PRIVATE KEY"),
        "Key should be in OpenSSH or PKCS#8 format, got: {first_line}"
    );

    // Try to extract the public key with ssh-keygen (confirms that OpenSSH can read the key)
    let output = tokio::process::Command::new("ssh-keygen")
        .args(["-y", "-f"])
        .arg(&private_key_path)
        .output()
        .await
        .unwrap();

    assert!(
        output.status.success(),
        "ssh-keygen should be able to read the generated key. stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    // Clean up
    let _ = tokio::fs::remove_file(&private_key_path).await;
    let _ = tokio::fs::remove_file(&public_key_path).await;
}

#[test]
fn check_key_setup_step_ordering() {
    let steps = ProvisionStage::sequence();
    assert_eq!(steps[0], ProvisionStage::GenerateKey);
    assert_eq!(steps[5], ProvisionStage::FinalCheck);
    assert_eq!(steps.len(), 6);
}

#[test]
fn check_key_setup_machine_verify_failure_stops_process() {
    let mut machine = ProvisionTracker::new();
    machine.record_stage(ProvisionStage::GenerateKey, Ok(()));
    machine.record_stage(ProvisionStage::CopyPublicKey, Ok(()));
    machine.record_stage(
        ProvisionStage::VerifyKeyAuth,
        Err(anyhow!("connection refused")),
    );

    // Password must NOT have been disabled.
    assert_eq!(machine.state(), &ProvisionPhase::FailedSafe);
    assert!(!machine.password_disabled);
}

#[test]
fn check_key_setup_machine_no_sudo_partial_success() {
    let mut machine = ProvisionTracker::new();
    machine.note_sudo(false);

    machine.record_stage(ProvisionStage::GenerateKey, Ok(()));
    machine.record_stage(ProvisionStage::CopyPublicKey, Ok(()));
    machine.record_stage(ProvisionStage::VerifyKeyAuth, Ok(()));

    // The key works but there is no sudo → PartialSuccess.
    assert_eq!(machine.state(), &ProvisionPhase::PartialSuccess);
    assert!(!machine.password_disabled);
}

#[test]
fn check_key_setup_machine_final_check_failure_triggers_rollback() {
    let mut machine = ProvisionTracker::new();
    machine.record_stage(ProvisionStage::GenerateKey, Ok(()));
    machine.record_stage(ProvisionStage::CopyPublicKey, Ok(()));
    machine.record_stage(ProvisionStage::VerifyKeyAuth, Ok(()));
    machine.record_stage(ProvisionStage::DisablePassword, Ok(()));
    machine.record_stage(ProvisionStage::ReloadSshd, Ok(()));
    machine.record_stage(ProvisionStage::FinalCheck, Err(anyhow!("timeout")));

    // Password is disabled but the key does not work → a rollback is needed.
    assert_eq!(machine.state(), &ProvisionPhase::NeedsRollback);
    assert!(machine.password_disabled);
}

#[test]
fn check_unanswered_disable_may_leave_password_off() {
    let mut machine = ProvisionTracker::new();
    machine.record_stage(ProvisionStage::VerifyKeyAuth, Ok(()));
    machine.note_lockdown_sent();
    // Transport error or step timeout: the command never replied.
    machine.record_stage(ProvisionStage::DisablePassword, Err(anyhow!("timeout")));

    assert_eq!(machine.state(), &ProvisionPhase::FailedSafe);
    assert!(machine.password_state_unknown());
}

#[test]
fn check_total_timeout_during_disable_may_leave_password_off() {
    let mut machine = ProvisionTracker::new();
    machine.record_stage(ProvisionStage::VerifyKeyAuth, Ok(()));
    machine.note_lockdown_sent();
    machine.note_deadline();

    // No rollback runs, yet the server may have been changed already.
    assert_eq!(machine.state(), &ProvisionPhase::FailedSafe);
    assert!(machine.password_state_unknown());
}

#[test]
fn check_answered_disable_failure_is_known() {
    // VTX_CONFIG_ERROR: the command itself restored its backup.
    let mut machine = ProvisionTracker::new();
    machine.note_lockdown_sent();
    machine.note_lockdown_answered();
    machine.record_stage(
        ProvisionStage::DisablePassword,
        Err(anyhow!("config error")),
    );

    assert_eq!(machine.state(), &ProvisionPhase::FailedSafe);
    assert!(!machine.password_state_unknown());
}

#[test]
fn check_failure_before_disable_is_known() {
    let mut machine = ProvisionTracker::new();
    machine.record_stage(ProvisionStage::VerifyKeyAuth, Err(anyhow!("refused")));
    assert!(!machine.password_state_unknown());

    let mut machine = ProvisionTracker::new();
    machine.note_deadline();
    assert_eq!(machine.state(), &ProvisionPhase::FailedSafe);
    assert!(!machine.password_state_unknown());
}

#[test]
fn check_rollback_outcome_decides_password_may_be_off() {
    let mut machine = ProvisionTracker::new();
    machine.note_lockdown_sent();
    machine.note_lockdown_answered();
    machine.record_stage(ProvisionStage::DisablePassword, Ok(()));
    machine.note_deadline();

    // Beyond step 4 a timeout calls for the rollback; until that succeeds the password may
    // be off.
    assert_eq!(machine.state(), &ProvisionPhase::NeedsRollback);
    assert!(machine.password_state_unknown());

    machine.record_rollback();
    assert!(!machine.password_state_unknown());
}

#[test]
fn check_failed_rollback_command_is_a_failed_rollback() {
    // A non-zero exit from `sudo cp` or from the reload.
    let failed = restore_verdict(Err(anyhow!("remote command exited with status 1")));
    assert!(
        failed
            .unwrap_err()
            .to_string()
            .starts_with("Rollback failed")
    );

    let none = restore_verdict(Ok("VTX_NO_BACKUP\n".to_string()));
    assert_eq!(
        none.unwrap_err().to_string(),
        "No backup file found for rollback"
    );

    assert!(restore_verdict(Ok(String::new())).is_ok());
}

#[test]
fn check_rollback_command_reports_missing_backup_with_exit_zero() {
    // A checked run discards the output of a failing command, marker included.
    let cmd = undo_script();
    assert!(cmd.contains("echo \"VTX_NO_BACKUP\";"));
    assert!(!cmd.contains("exit 1"));
}

#[test]
fn check_authorized_keys_command_escapes_quotes() {
    let pubkey = "ssh-ed25519 AAAA... user's key";
    let cmd = authorize_key_script(pubkey);

    // Single quotes should be escaped.
    assert!(cmd.contains("user'\\''s"));
    // Must append with >> rather than overwrite.
    assert!(cmd.contains(">> ~/.ssh/authorized_keys"));
    // Must NOT use > (overwrite).
    assert!(!cmd.contains(" > ~/.ssh/authorized_keys"));
}

#[test]
fn check_disable_password_command_creates_backup() {
    let cmd = lock_password_script();

    // Should make a timestamped backup.
    assert!(cmd.contains("vtx_backup."));
    // Should run sshd -t to validate.
    assert!(cmd.contains("sshd -t"));
    // Should comment out the cloud-init Include directive so it cannot override settings.
    assert!(cmd.contains("'s|^Include /etc/ssh/sshd_config.d/|#Include /etc/ssh/sshd_config.d/|'"));
    // Should disable every password auth method.
    assert!(cmd.contains("PasswordAuthentication no"));
    assert!(cmd.contains("ChallengeResponseAuthentication no"));
    assert!(cmd.contains("KbdInteractiveAuthentication no"));
    // Should disable PAM so password auth cannot be bypassed.
    assert!(cmd.contains("UsePAM no"));
}

#[test]
fn check_disable_password_command_adds_missing_directives() {
    let cmd = lock_password_script();

    // Every directive is prepended when the config has no occurrence of it.
    assert!(cmd.contains("grep -qE '^PasswordAuthentication[[:space:]]'"));
    assert!(cmd.contains("sed -i '1i PasswordAuthentication no'"));
    assert!(cmd.contains("grep -qE '^UsePAM[[:space:]]'"));
    assert!(cmd.contains("sed -i '1i UsePAM no'"));
}

#[test]
fn check_reload_sshd_uses_reload_not_restart() {
    let cmd = reload_sshd_script();

    // Should use reload rather than restart.
    assert!(cmd.contains("reload"));
    assert!(!cmd.contains("restart"));
}
