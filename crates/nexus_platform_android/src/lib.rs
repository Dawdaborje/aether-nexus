//! Android `SecretStore` (security.md section 5.3): every value is sealed with an AES-256-GCM key that lives in the Android
//! Keystore and never leaves it; the sealed bytes (`iv || ciphertext`) sit in one file per key in the app's private dir.
//! The file layer is plain Rust and tested here; `Keystore` (the JNI part) builds only for Android.
//!
//! shortcut: the key does not require user authentication (no biometric / unlock binding), and it is not StrongBox
//! only. Add `setUserAuthenticationRequired` when the offline cache arrives (delivery step 6).

use std::fs;
use std::path::PathBuf;

use nexus_platform::{PlatformError, SecretStore};

/// Seals and opens a value. Android: the Keystore. Tests: anything reversible.
pub trait Sealer: Send + Sync {
    fn seal(&self, plain: &[u8]) -> Result<Vec<u8>, PlatformError>;
    fn open(&self, sealed: &[u8]) -> Result<Vec<u8>, PlatformError>;
}

pub struct FileSecrets<S: Sealer> {
    dir: PathBuf,
    sealer: S,
}

fn io(e: std::io::Error) -> PlatformError {
    PlatformError(e.to_string())
}

impl<S: Sealer> FileSecrets<S> {
    pub fn new(dir: PathBuf, sealer: S) -> Result<Self, PlatformError> {
        fs::create_dir_all(&dir).map_err(io)?;
        Ok(Self { dir, sealer })
    }

    /// Keys become hex file names, so a key can never name a path outside `dir`.
    fn path(&self, key: &str) -> PathBuf {
        self.dir.join(key.bytes().map(|b| format!("{b:02x}")).collect::<String>())
    }
}

impl<S: Sealer> SecretStore for FileSecrets<S> {
    fn get(&self, key: &str) -> Result<Option<Vec<u8>>, PlatformError> {
        match fs::read(self.path(key)) {
            Ok(sealed) => self.sealer.open(&sealed).map(Some),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(io(e)),
        }
    }
    fn set(&self, key: &str, value: &[u8]) -> Result<(), PlatformError> {
        let path = self.path(key);
        let tmp = path.with_extension("tmp");
        fs::write(&tmp, self.sealer.seal(value)?).map_err(io)?;
        fs::rename(tmp, path).map_err(io)
    }
    fn delete(&self, key: &str) -> Result<(), PlatformError> {
        match fs::remove_file(self.path(key)) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(io(e)),
        }
    }
}

#[cfg(target_os = "android")]
mod keystore;
#[cfg(target_os = "android")]
pub use keystore::Keystore;

/// The store the Android app uses. `dir` is the app's private files dir.
#[cfg(target_os = "android")]
pub fn secrets(dir: PathBuf) -> Result<FileSecrets<Keystore>, PlatformError> {
    FileSecrets::new(dir.join("secrets"), Keystore::new("nexus_secrets"))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Not encryption: it only proves the file layer seals before it writes and opens after it reads.
    struct Reverse;
    impl Sealer for Reverse {
        fn seal(&self, p: &[u8]) -> Result<Vec<u8>, PlatformError> {
            Ok(p.iter().rev().copied().collect())
        }
        fn open(&self, s: &[u8]) -> Result<Vec<u8>, PlatformError> {
            self.seal(s)
        }
    }

    #[test]
    fn round_trip_and_paths() {
        let dir = std::env::temp_dir().join(format!("nx-secrets-{}", std::process::id()));
        let store = FileSecrets::new(dir.clone(), Reverse).unwrap();
        assert_eq!(store.get("a").unwrap(), None);
        store.set("a", b"abc").unwrap();
        assert_eq!(store.get("a").unwrap().unwrap(), b"abc");
        // Stored sealed, not in the clear.
        assert_eq!(fs::read(store.path("a")).unwrap(), b"cba");
        // A hostile key stays inside the dir.
        store.set("../../x", b"1").unwrap();
        assert!(store.path("../../x").starts_with(&dir));
        store.delete("a").unwrap();
        store.delete("a").unwrap();
        assert_eq!(store.get("a").unwrap(), None);
        fs::remove_dir_all(dir).unwrap();
    }
}
