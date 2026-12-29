use anyhow::{Context, bail};
use chrono::Utc;
use serde::{Deserialize, Serialize};
use std::path::Path;

use crate::paths::locations;

/// An SSH private key, reusable, that Vortyx SSH manages within `~/.config/vortyx-desktop/keys/`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct StoredKey {
    pub id: String,
    pub name: String,
    pub key_type: String,
    pub encrypted: bool,
    pub path: String,
    pub created_at: String,
}

/// Top-level wrapper of `~/.config/vortyx-desktop/keys.toml`.
#[derive(Debug, Default, Serialize, Deserialize)]
struct KeystoreDoc {
    #[serde(default)]
    keys: Vec<StoredKey>,
}

/// Reads the managed keys out of `~/.config/vortyx-desktop/keys.toml`.
///
/// Gives back an empty `Vec` when the file doesn't exist yet.
pub fn read_keystore() -> anyhow::Result<Vec<StoredKey>> {
    let path = locations::keystore_file().context("Cannot determine keys config path")?;
    if !path.exists() {
        return Ok(Vec::new());
    }

    let content = std::fs::read_to_string(&path)
        .with_context(|| format!("Failed to read {}", path.display()))?;
    let file: KeystoreDoc =
        toml::from_str(&content).with_context(|| format!("Failed to parse {}", path.display()))?;
    Ok(file.keys)
}

/// Saves the metadata of managed keys into `~/.config/vortyx-desktop/keys.toml` in an atomic way.
pub fn write_keystore(keys: &[StoredKey]) -> anyhow::Result<()> {
    let path = locations::keystore_file().context("Cannot determine keys config path")?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)
            .with_context(|| format!("Failed to create directory {}", dir.display()))?;
    }

    let file = KeystoreDoc {
        keys: keys.to_vec(),
    };
    let content = toml::to_string_pretty(&file).context("Failed to serialise managed keys")?;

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
    Ok(())
}

/// Examines a PEM / OpenSSH private key string and gives back `(key_type, encrypted)`.
pub fn sniff_private_key(pem: &str) -> anyhow::Result<(String, bool)> {
    let normalized = tidy_pem(pem);
    if normalized.trim().is_empty() {
        bail!("Private key cannot be empty");
    }

    match russh::keys::decode_secret_key(&normalized, None) {
        Ok(key) => Ok((key.algorithm().to_string(), false)),
        Err(russh::keys::Error::KeyIsEncrypted) => Ok(("encrypted".to_string(), true)),
        Err(e) => bail!("Invalid private key: {e}"),
    }
}

/// Checks a pasted private key and saves it within `~/.config/vortyx-desktop/keys/`,
/// then records it in `keys.toml`.
pub fn store_key(name: &str, private_key_pem: &str) -> anyhow::Result<StoredKey> {
    let trimmed_name = name.trim();
    if trimmed_name.is_empty() {
        bail!("Key name cannot be empty");
    }

    let normalized_pem = tidy_pem(private_key_pem);
    let (key_type, encrypted) = sniff_private_key(&normalized_pem)?;

    let keys_dir = locations::key_material_dir().context("Cannot determine keys directory")?;
    std::fs::create_dir_all(&keys_dir)
        .with_context(|| format!("Failed to create directory {}", keys_dir.display()))?;

    let mut keys = read_keystore()?;
    if keys
        .iter()
        .any(|k| k.name.eq_ignore_ascii_case(trimmed_name))
    {
        bail!("A key named '{trimmed_name}' already exists");
    }

    let id = fresh_key_id(trimmed_name, &keys);
    let key_path = keys_dir.join(&id);
    persist_private_key(&key_path, &normalized_pem)?;

    let entry = StoredKey {
        id,
        name: trimmed_name.to_string(),
        key_type,
        encrypted,
        path: key_path.to_string_lossy().to_string(),
        created_at: Utc::now().to_rfc3339(),
    };
    keys.push(entry.clone());
    write_keystore(&keys)?;
    Ok(entry)
}

/// Takes a managed key out of `keys.toml` and erases its key file from disk.
pub fn erase_key(id: &str) -> anyhow::Result<()> {
    let mut keys = read_keystore()?;
    let removed = keys
        .iter()
        .position(|k| k.id == id)
        .map(|idx| keys.remove(idx));

    if let Some(entry) = removed {
        write_keystore(&keys)?;
        let path = Path::new(&entry.path);
        if path.exists() {
            let _ = std::fs::remove_file(path);
        }
    }
    Ok(())
}

fn tidy_pem(pem: &str) -> String {
    let mut s = pem.replace("\r\n", "\n").trim().to_string();
    if !s.is_empty() {
        s.push('\n');
    }
    s
}

fn fresh_key_id(name: &str, existing: &[StoredKey]) -> String {
    let base: String = name
        .to_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect::<String>()
        .split('-')
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join("-");

    let base = if base.is_empty() {
        "key".to_string()
    } else {
        base
    };

    if !existing.iter().any(|k| k.id == base) {
        return base;
    }

    let mut suffix = 2u32;
    loop {
        let candidate = format!("{base}-{suffix}");
        if !existing.iter().any(|k| k.id == candidate) {
            return candidate;
        }
        suffix += 1;
    }
}

fn persist_private_key(path: &Path, pem: &str) -> anyhow::Result<()> {
    std::fs::write(path, pem.as_bytes())
        .with_context(|| format!("Failed to write key file {}", path.display()))?;

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))
            .with_context(|| format!("Failed to set 0600 permissions on {}", path.display()))?;
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn verifies_unique_key_id_sanitizes_and_deduplicates() {
        let existing = vec![StoredKey {
            id: "vps-prod".into(),
            name: "VPS Prod".into(),
            key_type: "ssh-ed25519".into(),
            encrypted: false,
            path: "/tmp/vps-prod".into(),
            created_at: "2026-01-01T00:00:00Z".into(),
        }];

        assert_eq!(fresh_key_id("My Server!", &existing), "my-server");
        assert_eq!(fresh_key_id("VPS Prod", &existing), "vps-prod-2");
        assert_eq!(fresh_key_id("---", &existing), "key");
    }

    #[test]
    fn verifies_inspect_rejects_empty_and_garbage() {
        assert!(sniff_private_key("").is_err());
        assert!(sniff_private_key("not a valid key").is_err());
    }
}
