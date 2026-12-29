//! The file a backup is written to: a JSON document whose small header always stays in
//! the clear, followed by either the data itself or — when the user set a password — a
//! sealed copy of it.
//!
//! JSON has no notion of a password, so protecting a backup means encrypting its body.
//! The password is stretched into a 256-bit key with Argon2id (slow on purpose, so that
//! guessing is expensive) and the body is sealed with AES-256-GCM. The header is fed in as
//! associated data: changing the version or the date after the fact breaks the seal, just
//! as altering the ciphertext does.

use argon2::{Algorithm, Argon2, Params, Version};
use base64::{Engine as _, engine::general_purpose::STANDARD as B64};
use ring::aead::{AES_256_GCM, Aad, LessSafeKey, NONCE_LEN, Nonce, UnboundKey};
use ring::rand::{SecureRandom, SystemRandom};
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use super::bundle::BackupData;
use super::error::BackupError;

/// Value of the `format` field, which tells a backup apart from any other JSON file.
pub const FORMAT: &str = "vortyx-backup";

/// Layout version of the file. It only moves when the structure changes in a way that an
/// older build could not read; adding an optional section does not count.
pub const SCHEMA: u32 = 1;

/// Shortest password accepted when sealing a backup.
pub const MIN_PASSWORD_CHARS: usize = 8;

/// Larger files are refused before they are parsed.
pub(crate) const MAX_FILE_BYTES: usize = 32 * 1024 * 1024;

const KEY_LEN: usize = 32;
const SALT_LEN: usize = 16;

// Cost used when sealing: 64 MiB of memory, 3 passes, a single lane.
const SEAL_MEMORY_KIB: u32 = 64 * 1024;
const SEAL_PASSES: u32 = 3;
const SEAL_LANES: u32 = 1;

// Limits on what is accepted when opening, so a crafted file cannot request an absurd
// amount of work. Anything inside them decrypts, whatever cost it was sealed with.
const OPEN_MEMORY_KIB: std::ops::RangeInclusive<u32> = 8..=1024 * 1024;
const OPEN_PASSES: std::ops::RangeInclusive<u32> = 1..=16;
const OPEN_LANES: std::ops::RangeInclusive<u32> = 1..=16;
const OPEN_SALT_LEN: std::ops::RangeInclusive<usize> = 8..=64;

const KDF_NAME: &str = "argon2id";
const CIPHER_NAME: &str = "aes-256-gcm";

/// The part of a backup that is readable without a password.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Header {
    pub format: String,
    pub schema: u32,
    /// Version of Vortyx SSH that wrote the file. Tolerated as absent so that a file without
    /// it can still be read — it is reported as an unknown version.
    #[serde(default)]
    pub app_version: String,
    /// When the file was written (RFC 3339, UTC).
    #[serde(default)]
    pub created_at: String,
    #[serde(default)]
    pub encrypted: bool,
}

/// How a password was turned into a key, and the nonce used to seal the body.
#[derive(Debug, Serialize, Deserialize)]
struct Protection {
    kdf: Kdf,
    cipher: Cipher,
    ciphertext: String,
}

#[derive(Debug, Serialize, Deserialize)]
struct Kdf {
    name: String,
    memory_kib: u32,
    passes: u32,
    lanes: u32,
    salt: String,
}

#[derive(Debug, Serialize, Deserialize)]
struct Cipher {
    name: String,
    nonce: String,
}

#[derive(Serialize)]
struct PlainOut<'a> {
    #[serde(flatten)]
    header: &'a Header,
    data: &'a BackupData,
}

#[derive(Serialize)]
struct SealedOut<'a> {
    #[serde(flatten)]
    header: &'a Header,
    protection: &'a Protection,
}

#[derive(Deserialize)]
struct PlainIn {
    data: BackupData,
}

#[derive(Deserialize)]
struct SealedIn {
    protection: Protection,
}

/// Reads only the header, checking that this really is a backup of a layout we know how
/// to read. Never needs a password.
pub fn read_header(text: &str) -> Result<Header, BackupError> {
    if text.len() > MAX_FILE_BYTES {
        return Err(BackupError::TooLarge);
    }
    let header: Header = serde_json::from_str(text).map_err(|_| BackupError::NotABackup)?;
    if header.format != FORMAT || header.schema == 0 {
        return Err(BackupError::NotABackup);
    }
    if header.schema > SCHEMA {
        return Err(BackupError::SchemaTooNew {
            found: header.schema,
            app_version: header.app_version,
        });
    }
    Ok(header)
}

/// Reads the whole backup, decrypting it when it is protected.
pub fn open(text: &str, password: Option<&str>) -> Result<(Header, BackupData), BackupError> {
    let header = read_header(text)?;
    if !header.encrypted {
        let body: PlainIn = serde_json::from_str(text).map_err(|_| BackupError::NotABackup)?;
        return Ok((header, body.data));
    }

    let password = password
        .filter(|p| !p.is_empty())
        .ok_or(BackupError::PasswordRequired)?;
    let SealedIn { protection } =
        serde_json::from_str(text).map_err(|_| BackupError::NotABackup)?;

    if protection.kdf.name != KDF_NAME || protection.cipher.name != CIPHER_NAME {
        return Err(BackupError::BadProtection);
    }
    let salt = decode(&protection.kdf.salt)?;
    let nonce = decode(&protection.cipher.nonce)?;
    let mut body = Zeroizing::new(decode(&protection.ciphertext)?);

    let key = derive_key(password, &protection.kdf, &salt)?;
    let nonce = Nonce::try_assume_unique_for_key(&nonce).map_err(|_| BackupError::BadProtection)?;
    let plain = cipher_key(&key)?
        .open_in_place(nonce, Aad::from(associated_data(&header)), &mut body)
        .map_err(|_| BackupError::WrongPassword)?;

    let data: BackupData = serde_json::from_slice(plain).map_err(|_| BackupError::WrongPassword)?;
    Ok((header, data))
}

/// Writes a backup as pretty-printed JSON. With a `password` the data is sealed; without one
/// it is written readable, secrets included.
pub fn seal(
    data: &BackupData,
    password: Option<&str>,
    app_version: &str,
    created_at: &str,
) -> Result<String, BackupError> {
    let mut header = Header {
        format: FORMAT.to_string(),
        schema: SCHEMA,
        app_version: app_version.to_string(),
        created_at: created_at.to_string(),
        encrypted: false,
    };

    let Some(password) = password else {
        return Ok(serde_json::to_string_pretty(&PlainOut {
            header: &header,
            data,
        })
        .map_err(anyhow::Error::from)?);
    };
    if password.chars().count() < MIN_PASSWORD_CHARS {
        return Err(BackupError::WeakPassword);
    }
    header.encrypted = true;

    let rng = SystemRandom::new();
    let mut salt = [0u8; SALT_LEN];
    let mut nonce_bytes = [0u8; NONCE_LEN];
    rng.fill(&mut salt).map_err(|_| BackupError::Entropy)?;
    rng.fill(&mut nonce_bytes)
        .map_err(|_| BackupError::Entropy)?;

    let kdf = Kdf {
        name: KDF_NAME.to_string(),
        memory_kib: SEAL_MEMORY_KIB,
        passes: SEAL_PASSES,
        lanes: SEAL_LANES,
        salt: B64.encode(salt),
    };
    let key = derive_key(password, &kdf, &salt)?;

    let mut body = Zeroizing::new(serde_json::to_vec(data).map_err(anyhow::Error::from)?);
    cipher_key(&key)?
        .seal_in_place_append_tag(
            Nonce::assume_unique_for_key(nonce_bytes),
            Aad::from(associated_data(&header)),
            &mut *body,
        )
        .map_err(|_| BackupError::BadProtection)?;

    let protection = Protection {
        kdf,
        cipher: Cipher {
            name: CIPHER_NAME.to_string(),
            nonce: B64.encode(nonce_bytes),
        },
        ciphertext: B64.encode(&*body),
    };
    Ok(serde_json::to_string_pretty(&SealedOut {
        header: &header,
        protection: &protection,
    })
    .map_err(anyhow::Error::from)?)
}

fn decode(text: &str) -> Result<Vec<u8>, BackupError> {
    B64.decode(text).map_err(|_| BackupError::BadProtection)
}

/// The header, flattened into bytes, that authenticates the sealed body.
fn associated_data(header: &Header) -> Vec<u8> {
    format!(
        "{}|{}|{}|{}",
        header.format, header.schema, header.app_version, header.created_at
    )
    .into_bytes()
}

fn cipher_key(key: &[u8; KEY_LEN]) -> Result<LessSafeKey, BackupError> {
    UnboundKey::new(&AES_256_GCM, key)
        .map(LessSafeKey::new)
        .map_err(|_| BackupError::BadProtection)
}

fn derive_key(
    password: &str,
    kdf: &Kdf,
    salt: &[u8],
) -> Result<Zeroizing<[u8; KEY_LEN]>, BackupError> {
    if !OPEN_MEMORY_KIB.contains(&kdf.memory_kib)
        || !OPEN_PASSES.contains(&kdf.passes)
        || !OPEN_LANES.contains(&kdf.lanes)
        || !OPEN_SALT_LEN.contains(&salt.len())
    {
        return Err(BackupError::BadProtection);
    }
    let params = Params::new(kdf.memory_kib, kdf.passes, kdf.lanes, Some(KEY_LEN))
        .map_err(|_| BackupError::BadProtection)?;
    let mut key = Zeroizing::new([0u8; KEY_LEN]);
    Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
        .hash_password_into(password.as_bytes(), salt, &mut *key)
        .map_err(|_| BackupError::BadProtection)?;
    Ok(key)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::recipes::{Recipe, RecipeScope};

    const VERSION: &str = "1.2.3";
    const WHEN: &str = "2026-01-02T03:04:05Z";

    fn sample() -> BackupData {
        BackupData {
            snippets: Some(vec![Recipe {
                name: "uptime".into(),
                command: "uptime".into(),
                scope: RecipeScope::Global,
                host: None,
                tags: None,
                params: None,
            }]),
            ..BackupData::default()
        }
    }

    #[test]
    fn verifies_a_plain_backup_round_trips_and_stays_readable() {
        let text = seal(&sample(), None, VERSION, WHEN).unwrap();
        assert!(text.contains("\"uptime\""));

        let (header, data) = open(&text, None).unwrap();
        assert!(!header.encrypted);
        assert_eq!(header.app_version, VERSION);
        assert_eq!(data.snippets.unwrap()[0].name, "uptime");
    }

    #[test]
    fn verifies_a_sealed_backup_hides_its_contents_but_not_its_header() {
        let text = seal(&sample(), Some("correct horse"), VERSION, WHEN).unwrap();
        assert!(!text.contains("uptime"), "the body must not be readable");

        // The header, and so the version warning, needs no password.
        let header = read_header(&text).unwrap();
        assert!(header.encrypted);
        assert_eq!(header.app_version, VERSION);
        assert_eq!(header.created_at, WHEN);
    }

    #[test]
    fn verifies_the_right_password_opens_a_sealed_backup() {
        let text = seal(&sample(), Some("correct horse"), VERSION, WHEN).unwrap();
        let (_, data) = open(&text, Some("correct horse")).unwrap();
        assert_eq!(data.snippets.unwrap()[0].command, "uptime");
    }

    #[test]
    fn verifies_a_wrong_or_missing_password_is_told_apart() {
        let text = seal(&sample(), Some("correct horse"), VERSION, WHEN).unwrap();
        assert!(matches!(
            open(&text, Some("battery staple")),
            Err(BackupError::WrongPassword)
        ));
        assert!(matches!(
            open(&text, None),
            Err(BackupError::PasswordRequired)
        ));
        assert!(matches!(
            open(&text, Some("")),
            Err(BackupError::PasswordRequired)
        ));
    }

    #[test]
    fn verifies_each_seal_uses_a_fresh_salt_and_nonce() {
        let a = seal(&sample(), Some("correct horse"), VERSION, WHEN).unwrap();
        let b = seal(&sample(), Some("correct horse"), VERSION, WHEN).unwrap();
        assert_ne!(a, b);
    }

    #[test]
    fn verifies_editing_the_header_of_a_sealed_backup_breaks_it() {
        let text = seal(&sample(), Some("correct horse"), VERSION, WHEN).unwrap();
        let forged = text.replace(VERSION, "9.9.9");
        assert!(matches!(
            open(&forged, Some("correct horse")),
            Err(BackupError::WrongPassword)
        ));
    }

    #[test]
    fn verifies_a_flipped_ciphertext_byte_is_rejected() {
        let text = seal(&sample(), Some("correct horse"), VERSION, WHEN).unwrap();
        let mut doc: serde_json::Value = serde_json::from_str(&text).unwrap();
        let sealed = doc["protection"]["ciphertext"].as_str().unwrap();
        let mut bytes = B64.decode(sealed).unwrap();
        bytes[0] ^= 0x01;
        doc["protection"]["ciphertext"] = B64.encode(bytes).into();
        assert!(matches!(
            open(&doc.to_string(), Some("correct horse")),
            Err(BackupError::WrongPassword)
        ));
    }

    #[test]
    fn verifies_a_short_password_is_refused_when_sealing() {
        assert!(matches!(
            seal(&sample(), Some("short"), VERSION, WHEN),
            Err(BackupError::WeakPassword)
        ));
    }

    #[test]
    fn verifies_files_that_are_not_backups_are_refused() {
        assert!(matches!(read_header("nope"), Err(BackupError::NotABackup)));
        assert!(matches!(read_header("{}"), Err(BackupError::NotABackup)));
        let other = r#"{"format":"something-else","schema":1,"app_version":"1","created_at":"x","encrypted":false}"#;
        assert!(matches!(read_header(other), Err(BackupError::NotABackup)));
    }

    #[test]
    fn verifies_a_newer_layout_is_refused_with_the_version_that_wrote_it() {
        let newer = format!(
            r#"{{"format":"{FORMAT}","schema":{},"app_version":"7.0.0","created_at":"x","encrypted":false}}"#,
            SCHEMA + 1
        );
        match read_header(&newer) {
            Err(BackupError::SchemaTooNew { found, app_version }) => {
                assert_eq!(found, SCHEMA + 1);
                assert_eq!(app_version, "7.0.0");
            }
            other => panic!("expected SchemaTooNew, got {other:?}"),
        }
    }

    #[test]
    fn verifies_a_crafted_file_cannot_demand_unbounded_work() {
        let text = seal(&sample(), Some("correct horse"), VERSION, WHEN).unwrap();
        let mut doc: serde_json::Value = serde_json::from_str(&text).unwrap();
        doc["protection"]["kdf"]["memory_kib"] = u32::MAX.into();
        assert!(matches!(
            open(&doc.to_string(), Some("correct horse")),
            Err(BackupError::BadProtection)
        ));
    }

    #[test]
    fn verifies_unknown_extra_fields_are_tolerated() {
        // A newer build of the same layout may add fields; they must not stop a read.
        let text = seal(&sample(), None, VERSION, WHEN).unwrap();
        let mut doc: serde_json::Value = serde_json::from_str(&text).unwrap();
        doc["added_later"] = true.into();
        doc["data"]["added_later"] = serde_json::json!({"x": 1});
        let (_, data) = open(&doc.to_string(), None).unwrap();
        assert!(data.snippets.is_some());
    }
}
