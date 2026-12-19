//! Sign-in building blocks of the native client (security.md section 5): PKCE, the device key and its proof, the return
//! address check, and where the tokens are kept. No network and no UI: `nexus_client` runs the flows with these.

mod device;
mod vault;

pub use device::DeviceKey;
pub use vault::Vault;

use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use rand::RngCore;
use sha2::{Digest, Sha256};
use url::Url;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AuthError {
    /// The address the browser came back to is not the one this sign-in asked for, or has no usable code.
    BadCallback,
    /// `state` is not the one this sign-in started with (NXS-SEC-38).
    StateMismatch,
    /// The server (or the person) refused the sign-in: the callback carried an `error`.
    Denied,
    /// The server's id changed (NXS-SEC-02): no token goes to it without the person's confirmation.
    ServerChanged { expected: String, got: String },
    Storage(String),
}

impl std::fmt::Display for AuthError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::BadCallback => write!(f, "the sign-in came back to the wrong address"),
            Self::StateMismatch => write!(f, "the sign-in did not start here"),
            Self::Denied => write!(f, "the sign-in was refused"),
            Self::ServerChanged { .. } => write!(f, "the server's identity changed"),
            Self::Storage(message) => write!(f, "secure storage: {message}"),
        }
    }
}

impl std::error::Error for AuthError {}

/// What one sign-in attempt keeps until the browser comes back (RFC 7636, S256).
#[derive(Debug, Clone)]
pub struct Pkce {
    pub verifier: String,
    pub challenge: String,
    pub state: String,
}

/// A new profile's id, made by the app. It names the profile's place in the secret store.
pub fn new_profile_id() -> String {
    random_b64(12)
}

fn random_b64(bytes: usize) -> String {
    let mut buf = vec![0u8; bytes];
    rand::rngs::OsRng.fill_bytes(&mut buf);
    URL_SAFE_NO_PAD.encode(buf)
}

pub fn challenge_of(verifier: &str) -> String {
    URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()))
}

impl Pkce {
    /// 256 bits of verifier (43 characters), 128 of state.
    pub fn new() -> Self {
        let verifier = random_b64(32);
        Self { challenge: challenge_of(&verifier), verifier, state: random_b64(16) }
    }
}

impl Default for Pkce {
    fn default() -> Self {
        Self::new()
    }
}

/// Equal without stopping at the first difference.
fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// The login code in the address the browser was sent back to. The address must be exactly the `redirect_uri` the sign-in
/// asked for (scheme, host, port and path) and carry the `state` it started with; anything else is not ours (NXS-SEC-38).
pub fn code_from_callback(callback: &str, redirect_uri: &str, state: &str) -> Result<String, AuthError> {
    let (got, want) = (Url::parse(callback).map_err(|_| AuthError::BadCallback)?, Url::parse(redirect_uri).map_err(|_| AuthError::BadCallback)?);
    if (got.scheme(), got.host_str(), got.port_or_known_default(), got.path()) != (want.scheme(), want.host_str(), want.port_or_known_default(), want.path()) {
        return Err(AuthError::BadCallback);
    }
    let param = |name: &str| got.query_pairs().find(|(k, _)| k == name).map(|(_, v)| v.into_owned());
    // State first: an `error` from a page we did not start must not look like our own refusal.
    if !param("state").is_some_and(|s| same(&s, state)) {
        return Err(AuthError::StateMismatch);
    }
    if param("error").is_some() {
        return Err(AuthError::Denied);
    }
    param("code").filter(|code| !code.is_empty() && code.len() <= 512).ok_or(AuthError::BadCallback)
}

/// Is `got` the server the credentials were made for (NXS-SEC-02)?
pub fn check_server(expected: &str, got: &str) -> Result<(), AuthError> {
    if same(expected, got) {
        Ok(())
    } else {
        Err(AuthError::ServerChanged { expected: expected.to_string(), got: got.to_string() })
    }
}

#[cfg(test)]
mod tests;
