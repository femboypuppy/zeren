//! What the phone link keeps on disk (`{device root}/phone-link.json`): this
//! computer's link key, the on/off switch, and the linked phones. A phone's
//! token is never stored, only its SHA-256.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use zeren_link::SecretKey;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LinkedPhone {
    /// The phone's link key (its endpoint id): who may connect.
    pub id: String,
    /// The phone's device id in the workspace (`android-…`).
    pub device_id: String,
    pub name: String,
    pub platform: String,
    /// SHA-256 (hex) of the phone's token.
    pub token_hash: String,
    /// Epoch ms.
    pub linked_at: i64,
    #[serde(default)]
    pub last_seen_at: Option<i64>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Persisted {
    #[serde(default)]
    secret_key: Option<String>,
    #[serde(default)]
    enabled: bool,
    #[serde(default)]
    phones: Vec<LinkedPhone>,
}

pub(super) struct Store {
    path: PathBuf,
    data: Mutex<Persisted>,
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

impl Store {
    pub(super) fn open(device_root: &Path) -> Self {
        let path = device_root.join("phone-link.json");
        let data = match std::fs::read(&path) {
            Ok(bytes) => serde_json::from_slice(&bytes).unwrap_or_else(|err| {
                // Unreadable: start over (phones must re-link) but keep the
                // old file for inspection.
                tracing::error!(%err, "phone link: settings unreadable; starting fresh");
                let _ = std::fs::rename(&path, path.with_extension("json.bad"));
                Persisted::default()
            }),
            Err(_) => Persisted::default(),
        };
        Self {
            path,
            data: Mutex::new(data),
        }
    }

    fn save(&self, data: &Persisted) {
        let Ok(bytes) = serde_json::to_vec_pretty(data) else {
            return;
        };
        let tmp = self.path.with_extension("json.tmp");
        let written = write_private(&tmp, &bytes).and_then(|()| std::fs::rename(&tmp, &self.path));
        if let Err(err) = written {
            tracing::error!(%err, path = %self.path.display(), "phone link: couldn't save settings");
        }
    }

    fn update<R>(&self, f: impl FnOnce(&mut Persisted) -> R) -> R {
        let mut data = lock(&self.data);
        let result = f(&mut data);
        self.save(&data);
        result
    }

    /// This computer's link key, made on first use.
    pub(super) fn secret_key(&self) -> SecretKey {
        let existing = lock(&self.data)
            .secret_key
            .as_deref()
            .and_then(zeren_link::secret_key_from_b64);
        if let Some(key) = existing {
            return key;
        }
        let key = SecretKey::generate();
        let text = zeren_link::secret_key_to_b64(&key);
        self.update(|data| data.secret_key = Some(text));
        key
    }

    pub(super) fn enabled(&self) -> bool {
        lock(&self.data).enabled
    }

    pub(super) fn set_enabled(&self, enabled: bool) {
        if self.enabled() != enabled {
            self.update(|data| data.enabled = enabled);
        }
    }

    pub(super) fn phones(&self) -> Vec<LinkedPhone> {
        lock(&self.data).phones.clone()
    }

    pub(super) fn phone(&self, id: &str) -> Option<LinkedPhone> {
        lock(&self.data).phones.iter().find(|p| p.id == id).cloned()
    }

    /// Links a phone. The same phone linking again (same key or same
    /// workspace device) replaces its old entry and token.
    pub(super) fn add_phone(&self, phone: LinkedPhone) {
        self.update(|data| {
            data.phones
                .retain(|p| p.id != phone.id && p.device_id != phone.device_id);
            data.phones.push(phone);
        });
    }

    pub(super) fn remove_phone(&self, id: &str) -> bool {
        self.update(|data| {
            let before = data.phones.len();
            data.phones.retain(|p| p.id != id);
            before != data.phones.len()
        })
    }

    pub(super) fn touch(&self, id: &str, at: i64) {
        self.update(|data| {
            if let Some(phone) = data.phones.iter_mut().find(|p| p.id == id) {
                phone.last_seen_at = Some(at);
            }
        });
    }
}

/// Owner-only on Unix (the file holds this computer's link key); Windows
/// profiles are already private to the user.
fn write_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(path)?;
    file.write_all(bytes)?;
    file.sync_all()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn phone(id: &str, device: &str) -> LinkedPhone {
        LinkedPhone {
            id: id.into(),
            device_id: device.into(),
            name: "Pixel".into(),
            platform: "android".into(),
            token_hash: "h".into(),
            linked_at: 1,
            last_seen_at: None,
        }
    }

    #[test]
    fn persists_key_switch_and_phones() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path());
        let key = store.secret_key();
        store.set_enabled(true);
        store.add_phone(phone("a", "android-1"));
        // Re-linking the same device replaces it.
        store.add_phone(phone("b", "android-1"));
        let reopened = Store::open(dir.path());
        assert_eq!(reopened.secret_key().public(), key.public());
        assert!(reopened.enabled());
        assert_eq!(reopened.phones().len(), 1);
        assert_eq!(reopened.phones()[0].id, "b");
        assert!(reopened.remove_phone("b"));
        assert!(Store::open(dir.path()).phones().is_empty());
    }
}
