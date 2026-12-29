//! Stages and phases of provisioning, along with the tracker that keeps a record of them.

use anyhow::{Result, anyhow};

// ---------------------------------------------------------------------------
// Constants
// ---------------------------------------------------------------------------

/// The separate steps that make up the key setup process.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum ProvisionStage {
    GenerateKey = 1,
    CopyPublicKey = 2,
    VerifyKeyAuth = 3,
    DisablePassword = 4,
    ReloadSshd = 5,
    FinalCheck = 6,
}

impl ProvisionStage {
    /// Gives every step, in sequence.
    pub fn sequence() -> Vec<Self> {
        vec![
            Self::GenerateKey,
            Self::CopyPublicKey,
            Self::VerifyKeyAuth,
            Self::DisablePassword,
            Self::ReloadSshd,
            Self::FinalCheck,
        ]
    }

    /// Description meant for people, to be displayed in the UI.
    pub fn caption(&self) -> &'static str {
        match self {
            Self::GenerateKey => "Generating Ed25519 key pair",
            Self::CopyPublicKey => "Copying public key to server",
            Self::VerifyKeyAuth => "Verifying key authentication",
            Self::DisablePassword => "Disabling password authentication",
            Self::ReloadSshd => "Reloading SSH service",
            Self::FinalCheck => "Final verification",
        }
    }
}

/// Outcome of the key setup process.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProvisionPhase {
    /// The setup has not begun yet.
    NotStarted,
    /// The setup is underway.
    InProgress,
    /// The setup finished with success (password auth disabled).
    Success,
    /// The setup succeeded in part (key works, but there is no sudo to disable password).
    PartialSuccess,
    /// The setup failed in a safe way (password auth NOT disabled).
    FailedSafe,
    /// The setup failed once the password was disabled — a rollback is required.
    NeedsRollback,
    /// The rollback has finished.
    RolledBack,
}

/// State machine that follows the progress of the key setup.
#[derive(Debug)]
pub struct ProvisionTracker {
    pub(super) phase: ProvisionPhase,
    pub(super) current_step: Option<ProvisionStage>,
    pub(super) has_sudo: bool,
    pub(super) password_disabled: bool,
    /// The step-4 command went out and no answer has come back. It is stored on the
    /// machine so that it outlives the total timeout dropping the running future.
    pub(super) disable_unanswered: bool,
}

impl ProvisionTracker {
    /// Builds a fresh state machine that begins in the NotStarted state.
    pub fn new() -> Self {
        Self {
            phase: ProvisionPhase::NotStarted,
            current_step: None,
            has_sudo: true,
            password_disabled: false,
            disable_unanswered: false,
        }
    }

    /// Gives the state at present.
    pub fn state(&self) -> &ProvisionPhase {
        &self.phase
    }

    /// Assigns the flag for sudo availability.
    pub fn note_sudo(&mut self, has_sudo: bool) {
        self.has_sudo = has_sudo;
    }

    /// Flags a step as complete, recording the result provided.
    ///
    /// The state machine is updated depending on the step that completed and on whether it succeeded.
    /// It carries out the safety invariants from tech-2.md B.3.3.
    pub fn record_stage(&mut self, step: ProvisionStage, result: Result<()>) {
        self.current_step = Some(step);

        match (step, result) {
            // Steps 1-2: failing is safe, the server has not been changed yet.
            (ProvisionStage::GenerateKey | ProvisionStage::CopyPublicKey, Err(_)) => {
                self.phase = ProvisionPhase::FailedSafe;
            }

            // Step 3 (VerifyKeyAuth): CRITICAL — on failure here, STOP.
            // Password must never be disabled unless the key has been verified.
            (ProvisionStage::VerifyKeyAuth, Err(_)) => {
                self.phase = ProvisionPhase::FailedSafe;
            }
            (ProvisionStage::VerifyKeyAuth, Ok(())) if !self.has_sudo => {
                // The key works, yet there is no sudo — a partial success.
                self.phase = ProvisionPhase::PartialSuccess;
            }

            // Step 4 (DisablePassword): the point of no return.
            (ProvisionStage::DisablePassword, Ok(())) => {
                self.password_disabled = true;
            }
            (ProvisionStage::DisablePassword, Err(_)) => {
                // Disabling the password failed — it's safe, halt at this point.
                self.phase = ProvisionPhase::FailedSafe;
            }

            // Step 5 (ReloadSshd): Largely safe (a reload does not kill existing connections).
            (ProvisionStage::ReloadSshd, Err(_)) => {
                // The reload failed, though the password is disabled already.
                // That could be fine if the daemon reloaded by itself, but it is risky.
                self.phase = ProvisionPhase::NeedsRollback;
            }

            // Step 6 (FinalCheck): Confirm the key still works once the reload is done.
            // On failure, the password is disabled and the key doesn't work — emergency rollback!
            (ProvisionStage::FinalCheck, Err(_)) => {
                self.phase = ProvisionPhase::NeedsRollback;
            }
            (ProvisionStage::FinalCheck, Ok(())) => {
                self.phase = ProvisionPhase::Success;
            }

            // Any other OK result → carry on.
            (_, Ok(())) => {
                self.phase = ProvisionPhase::InProgress;
            }
        }
    }

    /// Flags the rollback as finished.
    pub fn record_rollback(&mut self) {
        self.phase = ProvisionPhase::RolledBack;
        self.password_disabled = false;
    }

    /// Notes that the step-4 command is on the point of running.
    pub(super) fn note_lockdown_sent(&mut self) {
        self.disable_unanswered = true;
    }

    /// Notes that the step-4 command replied, which makes its effect known.
    pub(super) fn note_lockdown_answered(&mut self) {
        self.disable_unanswered = false;
    }

    /// Makes the run fail when the total timeout hits.
    pub(super) fn note_deadline(&mut self) {
        // Timing out is safe solely ahead of the point of no return.
        // After it the server has password auth disabled, so the run requires
        // the same rollback that a failed final check would receive.
        let step = if self.password_disabled {
            ProvisionStage::FinalCheck
        } else {
            ProvisionStage::VerifyKeyAuth
        };
        self.record_stage(step, Err(anyhow!("timed out")));
    }

    /// Tells whether a failed run, after any rollback attempt, could have left
    /// password login disabled: the rollback failed, or step 4 never replied.
    pub(super) fn password_state_unknown(&self) -> bool {
        self.disable_unanswered || self.phase == ProvisionPhase::NeedsRollback
    }
}

impl Default for ProvisionTracker {
    fn default() -> Self {
        Self::new()
    }
}
