use thiserror::Error;

/// Why a backup could not be written or read. The variants are kept apart so a caller can
/// react to them — a wrong password, for instance, keeps the dialog open.
#[derive(Debug, Error)]
pub enum BackupError {
    #[error("this file is not a Vortyx SSH backup")]
    NotABackup,
    #[error(
        "this backup uses a newer file layout (v{found}, written by Vortyx SSH {app_version}) \
         that this version cannot read; update the app first"
    )]
    SchemaTooNew { found: u32, app_version: String },
    #[error("this backup is protected: enter its password")]
    PasswordRequired,
    #[error("wrong password, or the backup file is damaged")]
    WrongPassword,
    #[error("the protection settings of this backup are not supported")]
    BadProtection,
    #[error(
        "the password must have at least {} characters",
        super::envelope::MIN_PASSWORD_CHARS
    )]
    WeakPassword,
    #[error("the backup file is too large")]
    TooLarge,
    #[error("the system could not provide random numbers")]
    Entropy,
    #[error("{0}")]
    Invalid(String),
    #[error(transparent)]
    Other(#[from] anyhow::Error),
}
