//! Stored SSH keys and saved command recipes.

use serde::{Deserialize, Serialize};

use vortyx_engine::config::keystore::StoredKey;
use vortyx_engine::config::recipes::{Recipe, RecipeScope};

/// Snippet scope, a mirror of `vortyx_engine::config::recipes::SnippetScope`. The
/// wire names are written in lowercase (`global`, `host`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "lowercase")]
pub enum RecipeScopePayload {
    Global,
    Host,
}

/// A saved command snippet in the form the frontend sees it. It goes across the
/// boundary in both directions — outbound for `list_recipes`, inbound for `store_recipe` —
/// which is why it derives `Deserialize` as well. Optional fields are left out when absent,
/// in line with the sparse `snippets.toml` on disk.
#[derive(Debug, Clone, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct RecipePayload {
    pub name: String,
    pub command: String,
    pub scope: RecipeScopePayload,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub host: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tags: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub params: Option<Vec<String>>,
}

/// Metadata describing a reusable SSH key that Vortyx SSH manages (private key material is never included).
#[derive(Debug, Clone, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct StoredKeyPayload {
    pub id: String,
    pub name: String,
    pub key_type: String,
    pub encrypted: bool,
    pub path: String,
    pub created_at: String,
}

impl From<&RecipeScope> for RecipeScopePayload {
    fn from(scope: &RecipeScope) -> Self {
        match scope {
            RecipeScope::Global => Self::Global,
            RecipeScope::Host => Self::Host,
        }
    }
}

impl From<&RecipeScopePayload> for RecipeScope {
    fn from(scope: &RecipeScopePayload) -> Self {
        match scope {
            RecipeScopePayload::Global => Self::Global,
            RecipeScopePayload::Host => Self::Host,
        }
    }
}

impl From<&Recipe> for RecipePayload {
    fn from(snippet: &Recipe) -> Self {
        Self {
            name: snippet.name.clone(),
            command: snippet.command.clone(),
            scope: (&snippet.scope).into(),
            host: snippet.host.clone(),
            tags: snippet.tags.clone(),
            params: snippet.params.clone(),
        }
    }
}

impl From<RecipePayload> for Recipe {
    fn from(payload: RecipePayload) -> Self {
        Self {
            name: payload.name,
            command: payload.command,
            scope: (&payload.scope).into(),
            host: payload.host,
            tags: payload.tags,
            params: payload.params,
        }
    }
}

impl From<&StoredKey> for StoredKeyPayload {
    fn from(key: &StoredKey) -> Self {
        Self {
            id: key.id.clone(),
            name: key.name.clone(),
            key_type: key.key_type.clone(),
            encrypted: key.encrypted,
            path: key.path.clone(),
            created_at: key.created_at.clone(),
        }
    }
}
