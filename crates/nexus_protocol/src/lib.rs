//! Wire types for `/api/nexus/v1/` (architecture.md section 7). No I/O.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const API_PREFIX: &str = "/api/nexus/v1";
/// Protocol versions this crate speaks.
pub const SUPPORTED_PROTOCOL: std::ops::RangeInclusive<u32> = 1..=1;

/// Request headers carrying the client descriptor. Servers treat them as claims (NXS-SEC-11).
pub const H_TARGET: &str = "X-Nexus-Target";
pub const H_CLIENT_VERSION: &str = "X-Nexus-Client-Version";
pub const H_WIDGETS: &str = "X-Nexus-Widgets";
pub const H_PROTOCOL: &str = "X-Nexus-Protocol";
pub const H_REQUEST_ID: &str = "X-Request-Id";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    Unauthenticated,
    SessionLocked,
    Denied,
    NotFound,
    Invalid,
    Conflict,
    RateLimited,
    ClientVersionUnsupported,
    SchemaUnsupported,
    RevisionGone,
    ServerError,
    Maintenance,
}

impl ErrorCode {
    /// Worth retrying automatically (with backoff)?
    pub fn is_transient(self) -> bool {
        matches!(self, Self::RateLimited | Self::ServerError | Self::Maintenance)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ErrorBody {
    pub code: ErrorCode,
    pub message: String,
    pub request_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retry_after: Option<u64>,
    /// Why, for a sign-in the app can act on: `authorization_pending`, `slow_down`, `access_denied`, `expired_token`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ErrorEnvelope {
    pub error: ErrorBody,
}

/// What the client says about itself on every request.
#[derive(Debug, Clone, PartialEq)]
pub struct ClientDescriptor {
    pub target: String,
    pub client_version: semver::Version,
    pub widgets_hash: String,
    pub protocol: u32,
}

impl ClientDescriptor {
    pub fn headers(&self) -> [(&'static str, String); 4] {
        [
            (H_TARGET, self.target.clone()),
            (H_CLIENT_VERSION, self.client_version.to_string()),
            (H_WIDGETS, self.widgets_hash.clone()),
            (H_PROTOCOL, self.protocol.to_string()),
        ]
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Discovery {
    pub server_id: String,
    pub protocol_min: u32,
    pub protocol_max: u32,
    pub auth_methods: Vec<AuthMethod>,
    /// Minimum client version per target (`desktop`, `mobile`).
    #[serde(default)]
    pub min_client_versions: BTreeMap<String, semver::Version>,
    #[serde(default)]
    pub organizations_selectable: bool,
    /// RFC 3339. Used only to detect gross clock skew, never for authorization.
    pub server_time: String,
    /// Left out when nobody can sign up here, and by servers older than sign-up.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sign_up: Option<SignUp>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SignUp {
    /// What a person may do after signing up: `join`, `business`. Others, from a newer server, are not drawn.
    #[serde(default)]
    pub choices: Vec<String>,
}

/// What someone can do first, or add later: `GET /start`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Start {
    pub has_organization: bool,
    /// The cards to choose from, as the server's administrator made them.
    pub ways: Vec<Way>,
    pub invitations: Vec<Invitation>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Invitation {
    pub id: String,
    #[serde(default)]
    pub organization: Option<String>,
    /// How the organization calls the role it gives.
    #[serde(default)]
    pub role_label: Option<String>,
}

/// One thing to start.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Way {
    pub id: String,
    pub label: String,
    #[serde(default)]
    pub words: String,
    /// SVG markup; empty for none.
    #[serde(default)]
    pub icon: String,
    /// What it does: `join` (an invitation) or `organization` (steps to make one). Others, from a newer server, are not drawn.
    pub to: String,
}

/// What is asked on the way: `GET /start/ways/{id}`. Made of the server's settings and its plugins' own questions.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
pub struct StartFlow {
    /// What the last button says.
    pub submit: String,
    pub steps: Vec<StartStep>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct StartStep {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub words: String,
    #[serde(default)]
    pub when: Option<When>,
    pub fields: Vec<StartField>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct StartField {
    pub id: String,
    pub label: String,
    #[serde(default)]
    pub help: Option<String>,
    /// `text`, `long_text`, `number`, `switch`, `choice` or `choices`.
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(default)]
    pub required: bool,
    #[serde(default)]
    pub default: Option<serde_json::Value>,
    #[serde(default)]
    pub options: Vec<StartOption>,
    #[serde(default)]
    pub when: Option<When>,
    /// Choosing an option answers other questions too: option, question, answer.
    #[serde(default)]
    pub sets: BTreeMap<String, BTreeMap<String, serde_json::Value>>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct StartOption {
    pub id: String,
    pub label: String,
    #[serde(default)]
    pub words: Option<String>,
    #[serde(default)]
    pub icon: Option<String>,
}

/// Asked only when an earlier question has one of these answers.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct When {
    pub field: String,
    pub any: Vec<String>,
}

/// The person is in an organization now.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Entered {
    pub organization: Organization,
    pub next: EnteredNext,
    /// The organization is there, but not every app it was to start with.
    #[serde(default)]
    pub apps_failed: bool,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Organization {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EnteredNext {
    /// This sign-in works there already.
    Open,
    /// It asks for a second factor, which only the browser can give.
    SignIn,
    /// This sign-in belongs to another organization: the new one needs a profile of its own.
    AddProfile,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AuthMethod {
    AuthorizationCodePkce,
    DeviceCode,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Negotiation {
    Use(u32),
    ServerTooOld,
    ClientTooOld,
}

impl Discovery {
    /// Highest protocol version both sides speak.
    pub fn negotiate(&self) -> Negotiation {
        let (lo, hi) = (*SUPPORTED_PROTOCOL.start(), *SUPPORTED_PROTOCOL.end());
        if self.protocol_max < lo {
            Negotiation::ServerTooOld
        } else if self.protocol_min > hi {
            Negotiation::ClientTooOld
        } else {
            Negotiation::Use(hi.min(self.protocol_max))
        }
    }

    /// Does the server accept this client version for `target`? (Policy hint, not security.)
    pub fn client_supported(&self, target: &str, version: &semver::Version) -> bool {
        self.min_client_versions.get(target).is_none_or(|min| version >= min)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LocalizedText {
    pub key: String,
    pub default: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Group {
    pub id: String,
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    pub pages: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CatalogPage {
    pub id: String,
    pub title: LocalizedText,
    pub route: String,
    pub revision: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Unavailable {
    pub id: String,
    pub reason: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub missing_widgets: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Catalog {
    pub etag: String,
    pub groups: Vec<Group>,
    pub pages: Vec<CatalogPage>,
    #[serde(default)]
    pub unavailable: Vec<Unavailable>,
}

impl Catalog {
    /// Structural checks on a server-supplied catalog (NXS-SEC-83: no empty groups).
    pub fn validate(&self) -> Result<(), String> {
        for g in &self.groups {
            if g.pages.is_empty() {
                return Err(format!("group {} is empty", g.id));
            }
            for p in &g.pages {
                if !self.pages.iter().any(|c| &c.id == p) {
                    return Err(format!("group {} lists unknown page {p}", g.id));
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(name: &str) -> String {
        let p = format!("{}/../../fixtures/protocol/{name}", env!("CARGO_MANIFEST_DIR"));
        std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("{p}: {e}"))
    }

    #[test]
    fn discovery_fixture_round_trips_and_negotiates() {
        let d: Discovery = serde_json::from_str(&fixture("discovery.json")).unwrap();
        assert_eq!(d.negotiate(), Negotiation::Use(1));
        let again: Discovery = serde_json::from_str(&serde_json::to_string(&d).unwrap()).unwrap();
        assert_eq!(d, again);
        assert!(!d.client_supported("desktop", &"0.0.9".parse().unwrap()));
        assert!(d.client_supported("desktop", &"1.2.0".parse().unwrap()));
        assert!(d.client_supported("unknown-target", &"0.0.1".parse().unwrap()));
    }

    #[test]
    fn negotiation_edges() {
        let mut d: Discovery = serde_json::from_str(&fixture("discovery.json")).unwrap();
        d.protocol_min = 2;
        d.protocol_max = 3;
        assert_eq!(d.negotiate(), Negotiation::ClientTooOld);
        d.protocol_min = 0;
        d.protocol_max = 0;
        assert_eq!(d.negotiate(), Negotiation::ServerTooOld);
    }

    #[test]
    fn catalog_fixture_is_valid_and_empty_group_is_rejected() {
        let mut c: Catalog = serde_json::from_str(&fixture("catalog.json")).unwrap();
        c.validate().unwrap();
        c.groups.push(Group { id: "x".into(), label: "X".into(), icon: None, pages: vec![] });
        assert!(c.validate().is_err());
    }

    #[test]
    fn error_envelope_fixture() {
        let e: ErrorEnvelope = serde_json::from_str(&fixture("error.json")).unwrap();
        assert_eq!(e.error.code, ErrorCode::RateLimited);
        assert!(e.error.code.is_transient());
        assert_eq!(e.error.retry_after, Some(30));
    }

    #[test]
    fn unknown_error_code_is_rejected_not_guessed() {
        let bad = r#"{"error":{"code":"teapot","message":"m","request_id":"r"}}"#;
        assert!(serde_json::from_str::<ErrorEnvelope>(bad).is_err());
    }
}
