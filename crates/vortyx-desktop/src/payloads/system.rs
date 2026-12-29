//! Updates, stages of provisioning and tray capability.

use serde::{Deserialize, Serialize};

use vortyx_engine::config::prefs::UpdatePrefs;
use vortyx_engine::releases::ReleaseNotice;
use vortyx_engine::ssh::provision::ProvisionStage;

/// What this desktop permits for the tray ( `configure_tray`): having an icon at all, and
/// hiding a minimized window into it.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct TrayCapabilityPayload {
    pub available: bool,
    pub minimize: bool,
}

/// A newer release that the app can offer. `version` is the latest version (no leading
/// `v`); `url` is the release page. The core `ReleaseNotice` has no release-notes field, so
/// none is invented.
#[derive(Debug, Clone, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct ReleaseNoticePayload {
    pub version: String,
    pub url: String,
    pub tag: String,
}

/// Preferences of the update checker, mirrors core `UpdatePrefs`. Crosses in both
/// directions: outbound for the settings screen, inbound for `store_update_prefs`.
#[derive(Debug, Clone, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct UpdatePrefsPayload {
    pub check_on_startup: bool,
    pub skip_version: String,
}

/// A single step of the auto key-setup flow, for the progress view (/). `index` is
/// 1-based (`1..=total`); `caption` is the human-readable label of the core. Maps from the
/// core `ProvisionStage`.
#[derive(Debug, Clone, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct ProvisionStagePayload {
    pub index: u8,
    pub total: u8,
    pub description: String,
}

impl From<&ReleaseNotice> for ReleaseNoticePayload {
    fn from(info: &ReleaseNotice) -> Self {
        Self {
            version: info.latest.clone(),
            url: info.page_url(),
            tag: info.tag.clone(),
        }
    }
}

impl From<&UpdatePrefs> for UpdatePrefsPayload {
    fn from(config: &UpdatePrefs) -> Self {
        Self {
            check_on_startup: config.check_on_startup,
            skip_version: config.skip_version.clone(),
        }
    }
}

impl From<UpdatePrefsPayload> for UpdatePrefs {
    fn from(payload: UpdatePrefsPayload) -> Self {
        Self {
            check_on_startup: payload.check_on_startup,
            skip_version: payload.skip_version,
        }
    }
}

impl From<ProvisionStage> for ProvisionStagePayload {
    fn from(step: ProvisionStage) -> Self {
        Self {
            // The core enum is a plain C-like discriminant (`GenerateKey = 1
            // ..= FinalCheck = 6`), so casting it yields the 1-based position directly.
            index: step as u8,
            total: ProvisionStage::sequence().len() as u8,
            description: step.caption().to_string(),
        }
    }
}
