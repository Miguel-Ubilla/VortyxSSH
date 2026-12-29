use anyhow::Context;
use serde::{Deserialize, Serialize};

use crate::paths::locations;

/// Scope that a command snippet has.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum RecipeScope {
    /// Usable with every host.
    Global,
    /// Usable only with one particular host (identified by name).
    Host,
}

/// A command snippet kept in `~/.config/vortyx-desktop/snippets.toml`.
/// It follows the format defined.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Recipe {
    pub name: String,
    pub command: String,
    pub scope: RecipeScope,
    /// Mandatory when `scope == Host`.
    pub host: Option<String>,
    pub tags: Option<Vec<String>>,
    /// Placeholder parameters with names, e.g. `["service_name"]`.
    pub params: Option<Vec<String>>,
}

/// Top-level container corresponding to the TOML array-of-tables format.
#[derive(Debug, Default, Serialize, Deserialize)]
pub struct RecipeDoc {
    #[serde(default)]
    pub snippets: Vec<Recipe>,
}

/// Reads snippets from `~/.config/vortyx-desktop/snippets.toml`.
///
/// An empty `Vec` is returned when the file does not exist yet.
///
/// # Errors
/// An error is returned when the file exists but cannot be read or parsed.
pub fn read_recipes() -> anyhow::Result<Vec<Recipe>> {
    let path = locations::library_file().context("Cannot determine snippets config path")?;

    if !path.exists() {
        return Ok(Vec::new());
    }

    let content = std::fs::read_to_string(&path)
        .with_context(|| format!("Failed to read {}", path.display()))?;

    let file: RecipeDoc =
        toml::from_str(&content).with_context(|| format!("Failed to parse {}", path.display()))?;

    Ok(file.snippets)
}

/// Saves snippets into `~/.config/vortyx-desktop/snippets.toml`.
///
/// # Errors
/// An error is returned when the directory cannot be created or when the file
/// cannot be written.
pub fn write_recipes(snippets: &[Recipe]) -> anyhow::Result<()> {
    let dir = locations::data_dir().context("Cannot determine app config directory")?;

    std::fs::create_dir_all(&dir)
        .with_context(|| format!("Failed to create directory {}", dir.display()))?;

    let path = dir.join("snippets.toml");

    let file = RecipeDoc {
        snippets: snippets.to_vec(),
    };
    let content = toml::to_string_pretty(&file).context("Failed to serialise snippets")?;

    // Write into a temp file and then rename it so the replacement is atomic (this avoids a
    // corrupt snippets.toml when the process is interrupted mid-write).
    let tmp_path = path.with_extension("toml.tmp");
    std::fs::write(&tmp_path, &content)
        .with_context(|| format!("Failed to write {}", tmp_path.display()))?;
    if let Err(e) = std::fs::rename(&tmp_path, &path) {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(e).with_context(|| {
            format!(
                "Failed to rename {} to {}",
                tmp_path.display(),
                path.display()
            )
        });
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let perms = std::fs::Permissions::from_mode(0o600);
        let _ = std::fs::set_permissions(&path, perms);
    }

    Ok(())
}
