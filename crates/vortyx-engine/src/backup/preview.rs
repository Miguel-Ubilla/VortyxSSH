//! What the user is shown after choosing a backup file, before anything is imported.

use super::bundle::{BackupData, Contents};
use super::compat::{Compat, compare};
use super::envelope::{self, Header};
use super::error::BackupError;

/// How far the inspection got.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PreviewState {
    /// The file was read in full; `contents` is filled in.
    Ready,
    /// The file is protected and no password was given yet.
    PasswordRequired,
    /// A password was given but it does not open the file.
    WrongPassword,
    /// The file uses a layout newer than this build understands; it cannot be imported.
    TooNew,
}

#[derive(Debug)]
pub struct Preview {
    pub state: PreviewState,
    /// Version of Vortyx SSH that wrote the file; empty if the file does not say.
    pub app_version: String,
    pub created_at: String,
    pub encrypted: bool,
    pub compat: Compat,
    pub contents: Option<Contents>,
}

/// Inspects `text` against the running `current` version. Reading the header never needs a
/// password, so the version warning can be shown before the user types one.
pub fn preview(text: &str, password: Option<&str>, current: &str) -> Result<Preview, BackupError> {
    let header = match envelope::read_header(text) {
        Ok(header) => header,
        Err(BackupError::SchemaTooNew { app_version, .. }) => {
            return Ok(Preview {
                state: PreviewState::TooNew,
                compat: compare(&app_version, current).or_newer(),
                app_version,
                created_at: String::new(),
                encrypted: false,
                contents: None,
            });
        }
        Err(e) => return Err(e),
    };

    let Header {
        app_version,
        created_at,
        encrypted,
        ..
    } = header;
    let compat = compare(&app_version, current);
    let opened = |state, contents| Preview {
        state,
        app_version: app_version.clone(),
        created_at: created_at.clone(),
        encrypted,
        compat,
        contents,
    };

    match envelope::open(text, password) {
        Ok((_, data)) => Ok(opened(PreviewState::Ready, Some(describe(&data)))),
        Err(BackupError::PasswordRequired) => Ok(opened(PreviewState::PasswordRequired, None)),
        Err(BackupError::WrongPassword) => Ok(opened(PreviewState::WrongPassword, None)),
        Err(e) => Err(e),
    }
}

fn describe(data: &BackupData) -> Contents {
    data.contents()
}

impl Compat {
    /// A layout newer than ours was necessarily written by a newer build, even if its version
    /// string is unreadable.
    fn or_newer(self) -> Self {
        if self == Self::Unknown {
            Self::Newer
        } else {
            self
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backup::envelope::{SCHEMA, seal};

    fn data() -> BackupData {
        BackupData {
            hosts: Some(vec![]),
            snippets: Some(vec![]),
            ..BackupData::default()
        }
    }

    #[test]
    fn verifies_a_plain_file_is_ready_with_its_contents() {
        let text = seal(&data(), None, "0.3.1", "2026-01-01T00:00:00Z").unwrap();
        let p = preview(&text, None, "0.3.1").unwrap();
        assert_eq!(p.state, PreviewState::Ready);
        assert_eq!(p.compat, Compat::Same);
        assert!(p.contents.is_some());
    }

    #[test]
    fn verifies_a_protected_file_shows_its_version_before_a_password_is_given() {
        let text = seal(
            &data(),
            Some("correct horse"),
            "0.2.0",
            "2026-01-01T00:00:00Z",
        )
        .unwrap();
        let p = preview(&text, None, "0.3.1").unwrap();
        assert_eq!(p.state, PreviewState::PasswordRequired);
        assert!(p.encrypted);
        assert_eq!(p.compat, Compat::Older);
        assert_eq!(p.app_version, "0.2.0");
        assert!(
            p.contents.is_none(),
            "nothing is revealed without the password"
        );
    }

    #[test]
    fn verifies_a_wrong_password_is_reported_without_an_error() {
        let text = seal(&data(), Some("correct horse"), "0.3.1", "x").unwrap();
        let p = preview(&text, Some("battery staple"), "0.3.1").unwrap();
        assert_eq!(p.state, PreviewState::WrongPassword);
        assert!(p.contents.is_none());
    }

    #[test]
    fn verifies_the_right_password_reveals_the_contents() {
        let text = seal(&data(), Some("correct horse"), "0.4.0", "x").unwrap();
        let p = preview(&text, Some("correct horse"), "0.3.1").unwrap();
        assert_eq!(p.state, PreviewState::Ready);
        assert_eq!(p.compat, Compat::Newer);
        assert!(p.contents.is_some());
    }

    #[test]
    fn verifies_a_newer_layout_is_blocked_and_flagged_as_newer() {
        let text = format!(
            r#"{{"format":"{}","schema":{},"app_version":"9.0.0","created_at":"x","encrypted":false}}"#,
            envelope::FORMAT,
            SCHEMA + 1
        );
        let p = preview(&text, None, "0.3.1").unwrap();
        assert_eq!(p.state, PreviewState::TooNew);
        assert_eq!(p.compat, Compat::Newer);
        assert_eq!(p.app_version, "9.0.0");
    }

    #[test]
    fn verifies_a_missing_version_is_unknown_not_a_failure() {
        let text = format!(
            r#"{{"format":"{}","schema":1,"data":{{}}}}"#,
            envelope::FORMAT
        );
        let p = preview(&text, None, "0.3.1").unwrap();
        assert_eq!(p.state, PreviewState::Ready);
        assert_eq!(p.compat, Compat::Unknown);
    }

    #[test]
    fn verifies_other_files_are_an_error() {
        assert!(matches!(
            preview("[1,2]", None, "0.3.1"),
            Err(BackupError::NotABackup)
        ));
    }
}
