//! Test doubles for the native client: in-memory platform pieces and a fake Nexus server (architecture.md section 11).
//! The fake models the real server's rules (PKCE, proof of possession, token rotation with reuse detection, ETags,
//! idempotency) so client tests can produce cases the real server makes awkward: a refresh that fails, a 503, a server
//! that changes its id. It is checked against the real server by the end-to-end script of the Aether repository.

mod server;

pub use server::{FakeServer, State};

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Mutex;

use nexus_platform::{Clock, Connectivity, DataDir, PlatformError, SecretStore};

/// A secret store in memory.
#[derive(Default)]
pub struct MemorySecrets(Mutex<HashMap<String, Vec<u8>>>);

impl MemorySecrets {
    pub fn keys(&self) -> Vec<String> {
        let mut keys: Vec<String> = self.0.lock().unwrap().keys().cloned().collect();
        keys.sort();
        keys
    }
}

impl SecretStore for MemorySecrets {
    fn get(&self, key: &str) -> Result<Option<Vec<u8>>, PlatformError> {
        Ok(self.0.lock().unwrap().get(key).cloned())
    }
    fn set(&self, key: &str, value: &[u8]) -> Result<(), PlatformError> {
        self.0.lock().unwrap().insert(key.to_string(), value.to_vec());
        Ok(())
    }
    fn delete(&self, key: &str) -> Result<(), PlatformError> {
        self.0.lock().unwrap().remove(key);
        Ok(())
    }
}

/// A clock that moves only when told.
pub struct FixedClock(AtomicU64);

impl FixedClock {
    pub fn new(now: u64) -> Self {
        Self(AtomicU64::new(now))
    }
    pub fn advance(&self, seconds: u64) {
        self.0.fetch_add(seconds, Ordering::SeqCst);
    }
}

impl Clock for FixedClock {
    fn now(&self) -> u64 {
        self.0.load(Ordering::SeqCst)
    }
}

/// A data directory at a path the test chose.
pub struct FixedDataDir(pub PathBuf);

impl DataDir for FixedDataDir {
    fn path(&self) -> PathBuf {
        self.0.clone()
    }
}

/// Connectivity that changes only when told. Starts online.
pub struct SwitchConnectivity(AtomicBool);

impl Default for SwitchConnectivity {
    fn default() -> Self {
        Self(AtomicBool::new(true))
    }
}

impl SwitchConnectivity {
    pub fn set(&self, online: bool) {
        self.0.store(online, Ordering::SeqCst);
    }
}

impl Connectivity for SwitchConnectivity {
    fn is_online(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn doubles_follow_the_traits() {
        let net = SwitchConnectivity::default();
        assert!(net.is_online());
        net.set(false);
        assert!(!net.is_online());
        assert_eq!(FixedDataDir("/x".into()).path(), PathBuf::from("/x"));
    }
}
