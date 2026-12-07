//! What the engine needs from the operating system, as traits (architecture.md section 3). Platform crates implement them;
//! `nexus_testkit` has in-memory ones. No dependencies, so every other crate can use it.
//!
//! shortcut: only the traits the engine and cache need (`SecretStore`, `Clock`, `DataDir`, `Connectivity`). The
//! device-feature traits arrive with device actions (step 7).

use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlatformError(pub String);

impl std::fmt::Display for PlatformError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.0)
    }
}

impl std::error::Error for PlatformError {}

/// The OS secret store (keychain, Secret Service, Credential Manager). Refresh tokens and the device key live only here
/// (security.md section 5.3). Methods are blocking, as the OS APIs are; the engine calls them off the async threads.
pub trait SecretStore: Send + Sync {
    fn get(&self, key: &str) -> Result<Option<Vec<u8>>, PlatformError>;
    fn set(&self, key: &str, value: &[u8]) -> Result<(), PlatformError>;
    /// Deleting something that is not there is not an error.
    fn delete(&self, key: &str) -> Result<(), PlatformError>;
}

/// Unix seconds. A trait so tests can move time.
pub trait Clock: Send + Sync {
    fn now(&self) -> u64;
}

/// The app's private directory (settings, and later the cache files). Never a shared or world-readable place.
pub trait DataDir: Send + Sync {
    fn path(&self) -> PathBuf;
}

/// What the OS believes about the network. A hint only: the engine decides online or offline from request outcomes first
/// (architecture.md section 4.3), so a wrong answer here must never block a request.
pub trait Connectivity: Send + Sync {
    fn is_online(&self) -> bool;
}

pub struct SystemClock;

impl Clock for SystemClock {
    fn now(&self) -> u64 {
        SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
    }
}
