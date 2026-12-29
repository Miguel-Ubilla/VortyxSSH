//! Provisioning run: connect, install, verify, lock down, or roll back.

use anyhow::{Context, Result, anyhow};
use std::path::PathBuf;
use std::time::Duration;
use tokio::time;
use tracing::{error, info, warn};

use crate::ssh::entry::HostEntry;
use crate::ssh::remote::{self, PasswordPlan, RemoteSession};

// ---------------------------------------------------------------------------
// Constant values
// ---------------------------------------------------------------------------

use super::*;

/// Runs the whole key setup process for a host.
///
/// Main entry point of Auto SSH Key Setup. It coordinates all 6 steps
/// with error handling, timeouts, and a rollback when something fails.
///
/// # Errors
/// An error is returned if any critical step fails. Password authentication is
/// only ever disabled once key authentication has been verified.
pub async fn provision_host(
    host: &HostEntry,
    password_session: &RemoteSession,
    key_type: KeyAlgorithm,
    progress_tx: Option<tokio::sync::mpsc::Sender<ProvisionStage>>,
) -> Result<ProvisionReport> {
    match drive_provisioning(host, password_session, key_type, progress_tx).await {
        (result, None) => Ok(result),
        (_, Some(error)) => Err(error),
    }
}

/// Performs the same process as [`provision_host`], but every outcome is returned
/// as the result: a failed run finishes as `FailedSafe`, `RolledBack` or `NeedsRollback`
/// (when the rollback failed), with `error_message` and `password_state_unknown` set.
pub async fn provision_detailed(
    host: &HostEntry,
    password_session: &RemoteSession,
    key_type: KeyAlgorithm,
    progress_tx: Option<tokio::sync::mpsc::Sender<ProvisionStage>>,
) -> ProvisionReport {
    drive_provisioning(host, password_session, key_type, progress_tx)
        .await
        .0
}

/// Common runner: yields the result, along with the error that a failed run ends in.
pub(super) async fn drive_provisioning(
    host: &HostEntry,
    password_session: &RemoteSession,
    key_type: KeyAlgorithm,
    progress_tx: Option<tokio::sync::mpsc::Sender<ProvisionStage>>,
) -> (ProvisionReport, Option<anyhow::Error>) {
    let mut machine = ProvisionTracker::new();
    let mut result = ProvisionReport {
        key_path: PathBuf::new(),
        state: ProvisionPhase::NotStarted,
        error_message: None,
        password_may_be_off: false,
    };

    // Both verification steps reconnect, so they go through the host's ProxyJump
    // chain just as every other connect does. With a fixed budget a bastion would
    // trip it before the connection got the time the engine allows for each hop.
    let verify_timeout = STAGE_DEADLINE.max(remote::dial_budget(host).await);
    let total_timeout = OVERALL_DEADLINE + verify_timeout.saturating_sub(STAGE_DEADLINE) * 2;

    let error = match time::timeout(
        total_timeout,
        provision_inner(
            host,
            password_session,
            key_type,
            verify_timeout,
            &mut machine,
            &mut result.key_path,
            progress_tx,
        ),
    )
    .await
    {
        Ok(Ok(())) => {
            result.state = machine.state().clone();
            return (result, None);
        }
        Ok(Err(e)) => {
            error!("Key setup failed for {}: {}", host.name, e);
            e
        }
        Err(_) => {
            machine.note_deadline();
            anyhow!(
                "Key setup timed out after {} seconds",
                total_timeout.as_secs()
            )
        }
    };

    result.state = machine.state().clone();
    result.error_message = Some(format!("{error:#}"));

    // Try a rollback when it is required.
    if matches!(machine.state(), ProvisionPhase::NeedsRollback) {
        if let Err(rollback_err) = restore_sshd(password_session).await {
            error!("Rollback failed: {}", rollback_err);
            result.error_message = Some(format!(
                "Setup failed AND rollback failed: {error}\nRollback error: {rollback_err}"
            ));
        } else {
            machine.record_rollback();
            result.state = ProvisionPhase::RolledBack;
        }
    }
    result.password_may_be_off = machine.password_state_unknown();

    (result, Some(error))
}

/// Inner implementation of the key setup process. `key_path` gets filled in as soon
/// as step 1 has produced the key, so a failed or timed-out run still reports it.
pub(super) async fn provision_inner(
    host: &HostEntry,
    password_session: &RemoteSession,
    key_type: KeyAlgorithm,
    verify_timeout: Duration,
    machine: &mut ProvisionTracker,
    key_path: &mut PathBuf,
    progress_tx: Option<tokio::sync::mpsc::Sender<ProvisionStage>>,
) -> Result<()> {
    // Step 1: create the key pair.
    info!("Step 1/6: Generating key pair for {}", host.name);
    if let Some(ref tx) = progress_tx {
        let _ = tx.send(ProvisionStage::GenerateKey).await;
    }
    let (private_key_path, public_key_path) = match mint_key_pair(&host.name, key_type).await {
        Ok(paths) => {
            machine.record_stage(ProvisionStage::GenerateKey, Ok(()));
            *key_path = paths.0.clone();
            paths
        }
        Err(e) => {
            machine.record_stage(
                ProvisionStage::GenerateKey,
                Err(anyhow!("Generation failed")),
            );
            return Err(e);
        }
    };

    // Step 2: transfer the public key to the server.
    info!("Step 2/6: Copying public key to server");
    if let Some(ref tx) = progress_tx {
        let _ = tx.send(ProvisionStage::CopyPublicKey).await;
    }
    let public_key_content = tokio::fs::read_to_string(&public_key_path)
        .await
        .context("Failed to read public key file")?;

    // Check the public key format prior to embedding it in a shell command.
    let public_key_trimmed = public_key_content.trim();
    if public_key_trimmed.contains('\n')
        || public_key_trimmed.contains('\r')
        || public_key_trimmed.contains('\0')
    {
        anyhow::bail!("Public key file contains invalid characters");
    }
    if !public_key_trimmed.starts_with("ssh-ed25519 ")
        && !public_key_trimmed.starts_with("ssh-rsa ")
        && !public_key_trimmed.starts_with("ecdsa-sha2-")
    {
        anyhow::bail!("Public key file has unrecognized key type");
    }

    let copy_cmd = authorize_key_script(&public_key_content);
    match time::timeout(STAGE_DEADLINE, password_session.run_line(&copy_cmd)).await {
        Ok(Ok(_)) => {
            machine.record_stage(ProvisionStage::CopyPublicKey, Ok(()));
        }
        Ok(Err(e)) => {
            machine.record_stage(ProvisionStage::CopyPublicKey, Err(anyhow!("Copy failed")));
            return Err(anyhow!("Failed to copy public key to server: {e}"));
        }
        Err(_) => {
            machine.record_stage(ProvisionStage::CopyPublicKey, Err(anyhow!("Copy failed")));
            return Err(anyhow!("Failed to copy public key to server: timeout"));
        }
    }

    // Step 3: check key authentication (CRITICAL).
    info!("Step 3/6: Verifying key authentication");
    if let Some(ref tx) = progress_tx {
        let _ = tx.send(ProvisionStage::VerifyKeyAuth).await;
    }
    let mut test_host = host.clone();
    test_host.identity_file = Some(private_key_path.to_string_lossy().to_string());
    test_host.password = None; // Require key-only auth.

    // Keys only: a password typed earlier in this session could let a broken key
    // through, and the next step switches password logins off.
    match time::timeout(verify_timeout, dial_keys_only(&test_host)).await {
        Ok(Ok(test_session)) => {
            info!("Key authentication verified successfully!");
            test_session.hang_up().await;
            machine.record_stage(ProvisionStage::VerifyKeyAuth, Ok(()));
        }
        Ok(Err(e)) => {
            machine.record_stage(ProvisionStage::VerifyKeyAuth, Err(anyhow!("Verify failed")));
            return Err(anyhow!(
                "Key authentication verification failed: {e}. Password NOT disabled."
            ));
        }
        Err(_) => {
            machine.record_stage(ProvisionStage::VerifyKeyAuth, Err(anyhow!("Verify failed")));
            return Err(anyhow!(
                "Key authentication verification timed out. Password NOT disabled."
            ));
        }
    }

    // Look for sudo availability. `run_checked` is needed here — the
    // probe's exit status is the answer, and plain `run_line` disregards it.
    info!("Checking sudo availability");
    match password_session
        .run_checked("sudo -n true 2>/dev/null")
        .await
    {
        Ok(_) => {
            info!("Sudo access confirmed");
        }
        Err(_) => {
            warn!("No sudo access — password authentication will NOT be disabled");
            machine.note_sudo(false);
            machine.record_stage(ProvisionStage::VerifyKeyAuth, Ok(())); // Cause PartialSuccess.
            return Ok(());
        }
    }

    // Step 4: turn off password authentication.
    info!("Step 4/6: Disabling password authentication");
    if let Some(ref tx) = progress_tx {
        let _ = tx.send(ProvisionStage::DisablePassword).await;
    }
    let disable_cmd = lock_password_script();
    machine.note_lockdown_sent();
    let disabled = time::timeout(STAGE_DEADLINE, password_session.run_line(&disable_cmd)).await;
    // What the command did to the server is revealed only by its own output.
    if matches!(disabled, Ok(Ok(_))) {
        machine.note_lockdown_answered();
    }
    match disabled {
        Ok(Ok(output)) if output.contains("VTX_NO_SUDO") => {
            machine.note_sudo(false);
            machine.record_stage(ProvisionStage::VerifyKeyAuth, Ok(()));
            return Ok(());
        }
        Ok(Ok(output)) if output.contains("VTX_CONFIG_ERROR") => {
            machine.record_stage(
                ProvisionStage::DisablePassword,
                Err(anyhow!("Config error")),
            );
            return Err(anyhow!("sshd config validation failed. Backup restored."));
        }
        Ok(Ok(_)) => {
            machine.record_stage(ProvisionStage::DisablePassword, Ok(()));
        }
        Ok(Err(e)) => {
            machine.record_stage(
                ProvisionStage::DisablePassword,
                Err(anyhow!("Disable failed")),
            );
            return Err(anyhow!("Failed to disable password authentication: {e}"));
        }
        Err(_) => {
            machine.record_stage(
                ProvisionStage::DisablePassword,
                Err(anyhow!("Disable failed")),
            );
            return Err(anyhow!(
                "Failed to disable password authentication: timeout"
            ));
        }
    }

    // Step 5: restart the sshd configuration.
    info!("Step 5/6: Reloading SSH daemon");
    if let Some(ref tx) = progress_tx {
        let _ = tx.send(ProvisionStage::ReloadSshd).await;
    }
    let reload_cmd = reload_sshd_script();
    match time::timeout(STAGE_DEADLINE, password_session.run_line(&reload_cmd)).await {
        Ok(Ok(_)) => {
            machine.record_stage(ProvisionStage::ReloadSshd, Ok(()));
        }
        Ok(Err(e)) => {
            machine.record_stage(ProvisionStage::ReloadSshd, Err(anyhow!("Reload failed")));
            return Err(anyhow!("Failed to reload SSH daemon: {e}"));
        }
        Err(_) => {
            machine.record_stage(ProvisionStage::ReloadSshd, Err(anyhow!("Reload failed")));
            return Err(anyhow!("Failed to reload SSH daemon: timeout"));
        }
    }

    // Step 6: last check — confirm the key keeps working after the reload.
    info!("Step 6/6: Final verification");
    if let Some(ref tx) = progress_tx {
        let _ = tx.send(ProvisionStage::FinalCheck).await;
    }
    match time::timeout(verify_timeout, dial_keys_only(&test_host)).await {
        Ok(Ok(final_session)) => {
            info!("Final verification passed! Key setup complete.");
            final_session.hang_up().await;
            machine.record_stage(ProvisionStage::FinalCheck, Ok(()));
            Ok(())
        }
        Ok(Err(e)) => {
            error!(
                "Final check failed: {}. Password is disabled but key doesn't work!",
                e
            );
            machine.record_stage(
                ProvisionStage::FinalCheck,
                Err(anyhow!("Final check failed")),
            );
            Err(anyhow!(
                "Final verification failed after disabling password. Attempting rollback."
            ))
        }
        Err(_) => {
            error!("Final check timed out. Password is disabled but key doesn't work!");
            machine.record_stage(
                ProvisionStage::FinalCheck,
                Err(anyhow!("Final check failed")),
            );
            Err(anyhow!(
                "Final verification timed out after disabling password. Attempting rollback."
            ))
        }
    }
}

/// Opens a connection using only the host's keys.
pub(super) async fn dial_keys_only(host: &HostEntry) -> Result<RemoteSession> {
    RemoteSession::open_with(host, PasswordPlan::KeysOnly).await
}

/// Tries to roll sshd_config back to the latest Vortyx SSH backup.
pub(super) async fn restore_sshd(session: &RemoteSession) -> Result<()> {
    warn!("Attempting emergency rollback of sshd_config");
    let rollback_cmd = undo_script();

    // Checked run: a restore or reload that failed must not be counted as a rollback.
    let output = time::timeout(STAGE_DEADLINE, session.run_checked(&rollback_cmd))
        .await
        .unwrap_or_else(|_| Err(anyhow!("timeout")));
    restore_verdict(output)
}

/// Interprets the checked run of the rollback command.
pub(super) fn restore_verdict(output: Result<String>) -> Result<()> {
    match output {
        Ok(output) if output.contains("VTX_NO_BACKUP") => {
            Err(anyhow!("No backup file found for rollback"))
        }
        Ok(_) => {
            info!("Rollback successful — password authentication restored");
            Ok(())
        }
        Err(e) => Err(anyhow!("Rollback failed: {e}")),
    }
}

/// Outcome of the key setup process.
#[derive(Debug, Clone)]
pub struct ProvisionReport {
    /// Location of the generated private key file; it is set as soon as step 1 produces it,
    /// so a failed run reports it too (empty when no key was made).
    pub key_path: PathBuf,
    /// State in which the setup process ended.
    pub state: ProvisionPhase,
    /// Error message in case the setup failed.
    pub error_message: Option<String>,
    /// A failed run might have left the server's password login off: either the
    /// rollback failed, or the outcome of the step-4 command is unknown.
    pub password_may_be_off: bool,
}
