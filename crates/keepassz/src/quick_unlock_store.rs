//! Quick Unlock kept after a restart (Windows, Settings → Security → Keep after restart).
//!
//! One vault at a time: the master password of the vault unlocked last, sealed to a key pair
//! that only Windows Hello can open ([`HelloKey`]). Kept in
//! `%LOCALAPPDATA%\keepassz\quick-unlock.json`, next to the Windows Hello credential it needs:
//! local rather than roaming, since that credential never leaves this PC.
//!
//! The key pair is made on the first Quick Unlock with Windows Hello (which shows the dialog
//! anyway); after that, every unlock and master password change re-seals the password to it
//! without a prompt. Unlocking another vault replaces the one kept.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as B64;
use keepassz_auth::persist::HelloKey;
use secrecy::SecretString;
use serde::{Deserialize, Serialize};

const FILE_VERSION: u32 = 1;

#[derive(Clone, Debug)]
pub struct StoredQuickUnlock {
    pub key: Arc<HelloKey>,
    /// The vault kept, if any (dropped when its password stops working).
    pub vault: Option<StoredVault>,
}

#[derive(Clone, Debug)]
pub struct StoredVault {
    pub path: PathBuf,
    pub keyfile: Option<PathBuf>,
    /// Master password sealed with [`HelloKey::seal`].
    pub sealed_password: Arc<Vec<u8>>,
}

#[derive(Serialize, Deserialize)]
struct FileBody {
    version: u32,
    hello_key: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    vault: Option<FileVault>,
}

#[derive(Serialize, Deserialize)]
struct FileVault {
    path: PathBuf,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    keyfile: Option<PathBuf>,
    password: String,
}

impl StoredQuickUnlock {
    pub fn new(key: HelloKey) -> Self {
        Self {
            key: Arc::new(key),
            vault: None,
        }
    }

    /// Keep `path`'s credentials (replacing the vault kept). No prompt.
    pub fn with_vault(
        &self,
        path: &Path,
        password: &SecretString,
        keyfile: Option<&Path>,
    ) -> Option<Self> {
        Some(Self {
            key: Arc::clone(&self.key),
            vault: Some(StoredVault {
                path: path.to_path_buf(),
                keyfile: keyfile.map(Path::to_path_buf),
                sealed_password: Arc::new(self.key.seal(password)?),
            }),
        })
    }

    pub fn without_vault(&self) -> Self {
        Self {
            key: Arc::clone(&self.key),
            vault: None,
        }
    }

    fn to_json(&self) -> serde_json::Result<String> {
        serde_json::to_string_pretty(&FileBody {
            version: FILE_VERSION,
            hello_key: B64.encode(self.key.to_bytes()),
            vault: self.vault.as_ref().map(|v| FileVault {
                path: v.path.clone(),
                keyfile: v.keyfile.clone(),
                password: B64.encode(v.sealed_password.as_slice()),
            }),
        })
    }

    fn from_json(text: &str) -> Option<Self> {
        let body: FileBody = serde_json::from_str(text).ok()?;
        if body.version != FILE_VERSION {
            return None;
        }
        let key = HelloKey::from_bytes(&B64.decode(body.hello_key).ok()?)?;
        let vault = body.vault.and_then(|v| {
            Some(StoredVault {
                path: v.path,
                keyfile: v.keyfile,
                sealed_password: Arc::new(B64.decode(v.password).ok()?),
            })
        });
        Some(Self {
            key: Arc::new(key),
            vault,
        })
    }
}

/// `%LOCALAPPDATA%\keepassz\quick-unlock.json` (elsewhere: next to `config.json`).
pub fn file_path() -> Option<PathBuf> {
    #[cfg(windows)]
    if let Some(local) = std::env::var_os("LOCALAPPDATA").filter(|p| !p.is_empty()) {
        return Some(
            PathBuf::from(local)
                .join("keepassz")
                .join("quick-unlock.json"),
        );
    }
    keepassz_core::AppConfig::default_path()
        .and_then(|p| p.parent().map(|dir| dir.join("quick-unlock.json")))
}

pub fn load() -> Option<StoredQuickUnlock> {
    StoredQuickUnlock::from_json(&std::fs::read_to_string(file_path()?).ok()?)
}

pub fn save(stored: &StoredQuickUnlock) {
    let Some(path) = file_path() else {
        return;
    };
    let Ok(body) = stored.to_json() else {
        return;
    };
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    // Write-then-rename so a crash never leaves half a file.
    let tmp = path.with_extension("json.tmp");
    if std::fs::write(&tmp, body).is_ok() {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600));
        }
        if std::fs::rename(&tmp, &path).is_err() {
            let _ = std::fs::remove_file(&tmp);
        }
    }
}

pub fn remove() {
    if let Some(path) = file_path() {
        let _ = std::fs::remove_file(path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A key in `HelloKey`'s byte format: version, challenge, public key (the X25519 base
    /// point, which seals fine), nonce, wrapped secret.
    fn key() -> HelloKey {
        let mut public_key = [0u8; 32];
        public_key[0] = 9;
        let mut bytes = vec![1u8];
        bytes.extend(
            (1u8..=32)
                .chain(public_key)
                .chain([5u8; 24])
                .chain([9u8; 48]),
        );
        HelloKey::from_bytes(&bytes).unwrap()
    }

    #[test]
    fn json_roundtrip_keeps_one_vault() {
        let stored = StoredQuickUnlock::new(key())
            .with_vault(
                Path::new(r"C:\Vaults\Personal.kdbx"),
                &SecretString::from("pw".to_string()),
                Some(Path::new(r"C:\Keys\personal.key")),
            )
            .unwrap();
        let json = stored.to_json().unwrap();
        assert!(!json.contains("\"pw\""));
        let back = StoredQuickUnlock::from_json(&json).unwrap();
        assert_eq!(*back.key, *stored.key);
        let vault = back.vault.unwrap();
        assert_eq!(vault.path, PathBuf::from(r"C:\Vaults\Personal.kdbx"));
        assert_eq!(vault.keyfile, Some(PathBuf::from(r"C:\Keys\personal.key")));
        assert_eq!(
            vault.sealed_password,
            stored.vault.as_ref().unwrap().sealed_password
        );

        // Another vault replaces it, with the same key.
        let other = stored
            .with_vault(
                Path::new(r"D:\Work\work.kdbx"),
                &SecretString::from("other".to_string()),
                None,
            )
            .unwrap();
        assert_eq!(*other.key, *stored.key);
        let vault = other.vault.unwrap();
        assert_eq!(vault.path, PathBuf::from(r"D:\Work\work.kdbx"));
        assert_eq!(vault.keyfile, None);
    }

    #[test]
    fn key_without_vault_roundtrips() {
        let json = StoredQuickUnlock::new(key()).to_json().unwrap();
        assert!(!json.contains("vault"));
        assert!(StoredQuickUnlock::from_json(&json).unwrap().vault.is_none());
    }

    #[test]
    fn rejects_other_versions_and_garbage() {
        let json = StoredQuickUnlock::new(key())
            .to_json()
            .unwrap()
            .replace("\"version\": 1", "\"version\": 2");
        assert!(StoredQuickUnlock::from_json(&json).is_none());
        assert!(StoredQuickUnlock::from_json("not json").is_none());
    }
}
