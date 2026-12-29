//! Auto SSH Key Setup
//!
//! Offers automatic SSH key generation and server configuration, to move
//! from password-based authentication over to key-based authentication.
//!
//! ## Safety Invariants
//! - Password authentication must never be disabled unless key auth has been verified
//! - Add to authorized_keys, never overwrite it
//! - Make a backup of sshd_config before every modification
//! - Warn about alternative access before turning password login off
//! - Record every operation in key_setup.log
//! - Private key 600, .ssh directory 700
//! - The private key must never be sent over the network

use std::time::Duration;

/// Upper limit on the length of the sanitized hostname used in the key filename.
const NAME_LEN_CAP: usize = 64;

/// Overall time limit for the whole key setup process.
const OVERALL_DEADLINE: Duration = Duration::from_secs(60);

/// Time limit for each individual SSH operation during key setup.
const STAGE_DEADLINE: Duration = Duration::from_secs(15);

/// SSH key types that can be generated.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyAlgorithm {
    /// Ed25519 (modern, fast, and the recommended choice).
    Ed25519,
}

impl KeyAlgorithm {
    /// Gives the file extension that belongs to this key type.
    pub fn file_suffix(&self) -> &'static str {
        match self {
            KeyAlgorithm::Ed25519 => "ed25519",
        }
    }
}

mod keygen;
mod progress;
mod run;
mod scripts;
pub use keygen::*;
pub use progress::*;
pub use run::*;
pub use scripts::*;

#[cfg(test)]
mod tests;
