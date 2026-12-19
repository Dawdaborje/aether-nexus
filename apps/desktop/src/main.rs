//! MyAether for desktops. Sign-ins are kept in the system keychain, everything else in the app's data folder.
#![cfg_attr(windows, windows_subsystem = "windows")]

use std::fs::{File, TryLockError};
use std::path::PathBuf;
use std::sync::Arc;

use keyring::{Entry, Error};
use nexus_platform::{PlatformError, SecretStore};
use nexus_ui_common::{APP_ID, APP_NAME};

/// One entry per key, under the app's id, so a custom build never sees MyAether's sign-ins by accident.
struct Keychain {
    service: String,
}

impl Keychain {
    fn entry(&self, key: &str) -> Result<Entry, PlatformError> {
        Entry::new(&self.service, key).map_err(failed)
    }
}

fn failed(e: Error) -> PlatformError {
    PlatformError(format!("the system keychain did not answer: {e}"))
}

impl SecretStore for Keychain {
    fn get(&self, key: &str) -> Result<Option<Vec<u8>>, PlatformError> {
        match self.entry(key)?.get_secret() {
            Ok(value) => Ok(Some(value)),
            Err(Error::NoEntry) => Ok(None),
            Err(e) => Err(failed(e)),
        }
    }
    fn set(&self, key: &str, value: &[u8]) -> Result<(), PlatformError> {
        self.entry(key)?.set_secret(value).map_err(failed)
    }
    fn delete(&self, key: &str) -> Result<(), PlatformError> {
        match self.entry(key)?.delete_credential() {
            Ok(()) | Err(Error::NoEntry) => Ok(()),
            Err(e) => Err(failed(e)),
        }
    }
}

/// The app's own folder, where each system keeps such things.
fn data_dir() -> Result<PathBuf, String> {
    let var = |name: &str| std::env::var_os(name).map(PathBuf::from).filter(|p| p.is_absolute());
    let base = if cfg!(windows) {
        var("APPDATA")
    } else if cfg!(target_os = "macos") {
        var("HOME").map(|home| home.join("Library/Application Support"))
    } else {
        var("XDG_DATA_HOME").or_else(|| var("HOME").map(|home| home.join(".local/share")))
    };
    let dir = base.ok_or("there is no home folder to keep the app's files in")?.join(APP_ID);
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    Ok(dir)
}

/// Held while the app runs. Two copies would both refresh one sign-in, and the server takes that for theft and ends it.
fn only_one(dir: &std::path::Path) -> Result<File, String> {
    let path = dir.join("running.lock");
    let file = File::create(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    match file.try_lock() {
        Ok(()) => Ok(file),
        Err(TryLockError::WouldBlock) => Err(format!("{APP_NAME} is already open")),
        Err(TryLockError::Error(e)) => Err(format!("{}: {e}", path.display())),
    }
}

fn main() -> Result<(), String> {
    let dir = data_dir()?;
    let _lock = only_one(&dir)?;
    let config = std::env::var_os("NEXUS_CONFIG").map_or_else(|| dir.join("config.toml"), Into::into);
    nexus_ui_common::run("desktop", Arc::new(Keychain { service: APP_ID.into() }), dir, config).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_second_copy_does_not_start() {
        let dir = std::env::temp_dir().join(format!("myaether-lock-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let first = only_one(&dir).unwrap();
        assert!(only_one(&dir).unwrap_err().contains("already open"));
        drop(first);
        assert!(only_one(&dir).is_ok());
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Needs a running, unlocked keychain: `cargo test -p aether_nexus_desktop -- --ignored`.
    #[test]
    #[ignore]
    fn the_keychain_keeps_bytes() {
        let store = Keychain { service: format!("{APP_ID}.test") };
        store.delete("k/1").unwrap();
        assert_eq!(store.get("k/1").unwrap(), None);
        store.set("k/1", &[0, 255, 7]).unwrap();
        store.set("k/2", b"other").unwrap();
        assert_eq!(store.get("k/1").unwrap(), Some(vec![0, 255, 7]));
        store.delete("k/1").unwrap();
        assert_eq!(store.get("k/1").unwrap(), None);
        assert_eq!(store.get("k/2").unwrap(), Some(b"other".to_vec()));
        store.delete("k/2").unwrap();
        store.delete("k/2").unwrap();
    }
}
