use base64::{engine::general_purpose::STANDARD, Engine};
use ed25519_dalek::{Signer, SigningKey};
use sha2::{Digest, Sha256};

/// The device's ed25519 key (security.md section 5.4). The server keeps the public half; a refresh must be signed with
/// this one, so a copied refresh token is no use on its own (NXS-SEC-39).
///
/// shortcut: the secret is a plain 32 byte seed in the secret store, not a hardware-backed key; platform crates can
/// provide one later behind the same methods.
pub struct DeviceKey(SigningKey);

impl DeviceKey {
    pub fn generate() -> Self {
        Self(SigningKey::generate(&mut rand::rngs::OsRng))
    }

    pub fn from_bytes(seed: &[u8; 32]) -> Self {
        Self(SigningKey::from_bytes(seed))
    }

    pub fn to_bytes(&self) -> [u8; 32] {
        self.0.to_bytes()
    }

    /// What the server registers, as base64 of the 32 raw bytes.
    pub fn public_key_b64(&self) -> String {
        STANDARD.encode(self.0.verifying_key().to_bytes())
    }

    /// The proof for a refresh: a signature over the hash of the refresh token being presented and the time, so it fits
    /// one token and one moment only. Base64 of the 64 byte signature.
    pub fn sign_refresh(&self, refresh_token: &str, timestamp: u64) -> String {
        let hash: String = Sha256::digest(refresh_token.as_bytes()).iter().map(|b| format!("{b:02x}")).collect();
        STANDARD.encode(self.0.sign(format!("nexus-refresh:{hash}:{timestamp}").as_bytes()).to_bytes())
    }
}

impl std::fmt::Debug for DeviceKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "DeviceKey(..)")
    }
}
