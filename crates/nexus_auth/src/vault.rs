use std::sync::Arc;

use nexus_platform::SecretStore;

use crate::{AuthError, DeviceKey};

/// What the app keeps for one server, in the OS secret store and nowhere else: the refresh token, the device key and the
/// device id. The access token is never stored (security.md section 5.3). Everything is under the server's id, so a
/// credential cannot be found for another server (NXS-SEC-02).
#[derive(Clone)]
pub struct Vault {
    store: Arc<dyn SecretStore>,
    prefix: String,
}

fn storage(error: nexus_platform::PlatformError) -> AuthError {
    log::error!("secret store failed: {}", error.0);
    AuthError::Storage(error.0)
}

impl Vault {
    /// `server_id` comes from the server, so it is checked before it becomes part of a key.
    pub fn new(store: Arc<dyn SecretStore>, server_id: &str) -> Result<Self, AuthError> {
        let plain = !server_id.is_empty() && server_id.len() <= 128 && server_id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
        if !plain {
            return Err(AuthError::Storage("the server's id is not a plain identifier".into()));
        }
        Ok(Self { store, prefix: format!("nexus/{server_id}/") })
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

    /// Sign-out and server removal: everything of this server goes (NXS-SEC-32).
    pub fn clear(&self) -> Result<(), AuthError> {
        for name in ["refresh", "device_key", "device_id"] {
            self.store.delete(&format!("{}{name}", self.prefix)).map_err(storage)?;
        }
        Ok(())
    }
}
