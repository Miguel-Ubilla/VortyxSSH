//! Export and import of the whole configuration: what the user is shown about a backup file
//! before importing it, and what an import changed.

use serde::Serialize;

use vortyx_engine::backup::{Compat, ImportReport, Preview, PreviewState};

/// How far the inspection of a file got.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub enum BackupStatePayload {
    Ready,
    PasswordRequired,
    WrongPassword,
    TooNew,
}

/// How the version that wrote the file relates to the running one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub enum BackupCompatPayload {
    Same,
    Older,
    Newer,
    Unknown,
}

/// Result of inspecting a backup file. The counts are zero until `state` is `ready`.
#[derive(Debug, Clone, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct BackupPreviewPayload {
    pub state: BackupStatePayload,
    pub app_version: String,
    pub created_at: String,
    pub encrypted: bool,
    pub compat: BackupCompatPayload,
    pub hosts: u32,
    pub snippets: u32,
    pub keys: u32,
    pub has_secrets: bool,
    /// Sections the file lacks — a sign it was written by an older version.
    pub missing: Vec<String>,
}

/// What an import changed. `ui` holds the interface preferences as JSON text, for the
/// frontend to apply.
#[derive(Debug, Clone, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct BackupReportPayload {
    pub hosts_added: u32,
    pub hosts_updated: u32,
    pub snippets_added: u32,
    pub snippets_updated: u32,
    pub keys_added: u32,
    pub keys_reused: u32,
    pub hosts_without_key: u32,
    pub ui: Option<String>,
}

fn count(n: usize) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

impl From<PreviewState> for BackupStatePayload {
    fn from(state: PreviewState) -> Self {
        match state {
            PreviewState::Ready => Self::Ready,
            PreviewState::PasswordRequired => Self::PasswordRequired,
            PreviewState::WrongPassword => Self::WrongPassword,
            PreviewState::TooNew => Self::TooNew,
        }
    }
}

impl From<Compat> for BackupCompatPayload {
    fn from(compat: Compat) -> Self {
        match compat {
            Compat::Same => Self::Same,
            Compat::Older => Self::Older,
            Compat::Newer => Self::Newer,
            Compat::Unknown => Self::Unknown,
        }
    }
}

impl From<Preview> for BackupPreviewPayload {
    fn from(preview: Preview) -> Self {
        let contents = preview.contents;
        Self {
            state: preview.state.into(),
            app_version: preview.app_version,
            created_at: preview.created_at,
            encrypted: preview.encrypted,
            compat: preview.compat.into(),
            hosts: contents.as_ref().map_or(0, |c| count(c.hosts)),
            snippets: contents.as_ref().map_or(0, |c| count(c.snippets)),
            keys: contents.as_ref().map_or(0, |c| count(c.keys)),
            has_secrets: contents.as_ref().is_some_and(|c| c.has_secrets),
            missing: contents
                .map(|c| c.missing.iter().map(|s| (*s).to_string()).collect())
                .unwrap_or_default(),
        }
    }
}

impl From<ImportReport> for BackupReportPayload {
    fn from(report: ImportReport) -> Self {
        Self {
            hosts_added: count(report.hosts_added),
            hosts_updated: count(report.hosts_updated),
            snippets_added: count(report.snippets_added),
            snippets_updated: count(report.snippets_updated),
            keys_added: count(report.keys_added),
            keys_reused: count(report.keys_reused),
            hosts_without_key: count(report.hosts_without_key),
            ui: report.ui.map(|v| v.to_string()),
        }
    }
}
