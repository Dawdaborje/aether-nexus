//! The native client's network layer: HTTP to `/api/nexus/v1`, and a [`Connection`] that signs in, keeps the tokens and
//! refreshes them. No UI and no page logic (`nexus_engine` has those).
//!
//! Transport rules (security.md section 7): the platform trust store and no way to skip validation (NXS-SEC-01), HTTPS
//! only (plain HTTP for loopback in debug builds only, NXS-SEC-03), no redirects, bounded time and size.

mod connection;
mod http;

pub use connection::{device_start, ActionOutcome, Connection, DeviceGrant, DeviceInfo, DevicePoll, Rows};
pub use http::{discover, Http, Reply};

use nexus_protocol::ErrorCode;

/// An error answer from the server (`{ "error": { code, message, request_id } }`).
#[derive(Debug, Clone, PartialEq)]
pub struct ApiError {
    pub status: u16,
    pub code: ErrorCode,
    pub message: String,
    pub request_id: String,
    /// Seconds the server asked us to wait.
    pub retry_after: Option<u64>,
    /// What a device-code sign-in answered, when it is waiting or refused (see `ErrorBody::reason`).
    pub reason: Option<String>,
}

#[derive(Debug)]
pub enum Error {
    /// The server could not be reached, or the connection broke.
    Network(String),
    /// The server answered with an error.
    Api(ApiError),
    /// The refresh token is gone or was refused: the person has to sign in again (the app is `Locked`).
    SignedOut,
    /// The server's id is not the one the credentials were made for (NXS-SEC-02).
    ServerChanged { expected: String, got: String },
    /// A response was bigger than this client reads.
    TooLarge,
    /// A response that is not what the protocol says, or a protocol version this client cannot speak.
    Bad(String),
    /// An address this client will not connect to.
    BadAddress(String),
    /// The secret store failed.
    Storage(String),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Network(m) => write!(f, "could not reach the server: {m}"),
            Self::Api(e) => write!(f, "{} ({:?}, request {})", e.message, e.code, e.request_id),
            Self::SignedOut => write!(f, "sign in again"),
            Self::ServerChanged { .. } => write!(f, "the server's identity changed"),
            Self::TooLarge => write!(f, "the server's answer is too large"),
            Self::Bad(m) => write!(f, "unexpected answer: {m}"),
            Self::BadAddress(m) => write!(f, "{m}"),
            Self::Storage(m) => write!(f, "secure storage: {m}"),
        }
    }
}

impl std::error::Error for Error {}

impl From<nexus_auth::AuthError> for Error {
    fn from(error: nexus_auth::AuthError) -> Self {
        match error {
            nexus_auth::AuthError::ServerChanged { expected, got } => Self::ServerChanged { expected, got },
            other => Self::Storage(other.to_string()),
        }
    }
}
