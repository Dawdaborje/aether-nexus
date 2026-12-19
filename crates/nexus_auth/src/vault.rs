use std::sync::Arc;

use nexus_platform::SecretStore;

use crate::{AuthError, DeviceKey};

/// What the app keeps for one profile (an account on a server), in the OS secret store and nowhere else: the refresh token,
/// the device key and the device id. The access token is never stored (security.md section 5.3). Everything is under the
/// server's id and the profile's, so a credential cannot be found for another server (NXS-SEC-02) or another account.
#[derive(Clone)]
pub struct Vault {
    store: Arc<dyn SecretStore>,
    prefix: String,
}

/// The refresh token is last: a copy that has it is complete (`adopt_unprofiled`).
const NAMES: [&str; 3] = ["device_key", "device_id", "refresh"];

/// Server ids come from the server, so they are checked before they become part of a key.
fn plain(id: &str) -> bool {
    !id.is_empty() && id.len() <= 128 && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

fn storage(error: nexus_platform::PlatformError) -> AuthError {
    log::error!("secret store failed: {}", error.0);
    AuthError::Storage(error.0)
}

impl Vault {
    pub fn new(store: Arc<dyn SecretStore>, server_id: &str, profile: &str) -> Result<Self, AuthError> {
        if !plain(server_id) {
            return Err(AuthError::Storage("the server's id is not a plain identifier".into()));
        }
        if !plain(profile) {
            return Err(AuthError::Storage("the profile's id is not a plain identifier".into()));
        }
        Ok(Self { store, prefix: format!("nexus/{server_id}/{profile}/") })
    }

    /// Take over the sign-in an app without profiles kept for `server_id`. The old copy is deleted only after the new one
    /// is read back, and a profile that already has its own sign-in keeps it, so this is safe to run again.
    pub fn adopt_unprofiled(&self, server_id: &str) -> Result<(), AuthError> {
        if !plain(server_id) {
            return Err(AuthError::Storage("the server's id is not a plain identifier".into()));
        }
        let old = Self { store: self.store.clone(), prefix: format!("nexus/{server_id}/") };
        if self.refresh_token()?.is_none() {
            for name in NAMES {
                let Some(value) = old.get(name)? else { continue };
                self.set(name, &value)?;
                if self.get(name)?.as_ref() != Some(&value) {
                    return Err(AuthError::Storage("the saved sign-in could not be moved".into()));
                }
            }
        }
        old.clear()
    }

    fn get(&self, name: &str) -> Result<Option<Vec<u8>>, AuthError> {
        self.store.get(&format!("{}{name}", self.prefix)).map_err(storage)
    }

    fn set(&self, name: &str, value: &[u8]) -> Result<(), AuthError> {
        self.store.set(&format!("{}{name}", self.prefix), value).map_err(storage)
    }

    fn text(&self, name: &str) -> Result<Option<String>, AuthError> {
        Ok(self.get(name)?.and_then(|bytes| String::from_utf8(bytes).ok()))
    }

    pub fn device_key(&self) -> Result<Option<DeviceKey>, AuthError> {
        Ok(self.get("device_key")?.and_then(|bytes| <[u8; 32]>::try_from(bytes).ok()).map(|seed| DeviceKey::from_bytes(&seed)))
    }

    pub fn save_device_key(&self, key: &DeviceKey) -> Result<(), AuthError> {
        self.set("device_key", &key.to_bytes())
    }

    pub fn device_id(&self) -> Result<Option<String>, AuthError> {
        self.text("device_id")
    }

    pub fn save_device_id(&self, id: &str) -> Result<(), AuthError> {
        self.set("device_id", id.as_bytes())
    }

    pub fn refresh_token(&self) -> Result<Option<String>, AuthError> {
        self.text("refresh")
    }

    pub fn save_refresh_token(&self, token: &str) -> Result<(), AuthError> {
        self.set("refresh", token.as_bytes())
    }

    /// A refresh token the server no longer accepts is useless; the device key stays for the next sign-in.
    pub fn forget_refresh_token(&self) -> Result<(), AuthError> {
        self.store.delete(&format!("{}refresh", self.prefix)).map_err(storage)
    }

    /// Sign-out: everything of this profile goes, and nothing of another (NXS-SEC-32).
    pub fn clear(&self) -> Result<(), AuthError> {
        for name in NAMES.iter().rev() {
            self.store.delete(&format!("{}{name}", self.prefix)).map_err(storage)?;
        }
        Ok(())
    }
}
