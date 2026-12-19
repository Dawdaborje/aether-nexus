use std::sync::Arc;

use nexus_auth::{check_server, DeviceKey, Vault};
use nexus_platform::Clock;
use nexus_protocol::{Catalog, Entered, Start, StartFlow};
use reqwest::Method;
use serde::Deserialize;
use serde_json::{json, Map, Value};

use crate::{ApiError, Error, Http, Reply};

/// A fresh access token is asked for this many seconds before the old one runs out.
const EARLY: u64 = 30;

/// What the server is told about this installation when it signs in (shown to the person in their list of devices).
#[derive(Debug, Clone)]
pub struct DeviceInfo {
    pub name: String,
    pub platform: String,
    pub app_version: String,
}

/// What the server says to start a device-code sign-in: show `user_code`, tell the person to open `verification_path` on the
/// server's web app, and poll every `interval` seconds until `expires_in` runs out.
#[derive(Debug, Clone, Deserialize)]
pub struct DeviceGrant {
    pub device_code: String,
    pub user_code: String,
    pub verification_path: String,
    pub expires_in: u64,
    pub interval: u64,
}

pub enum DevicePoll {
    /// The person has not decided yet.
    Pending,
    /// Ask less often (add a few seconds to the interval).
    SlowDown,
    Done(Box<Connection>),
}

/// Ask the server for a device code. No sign-in is needed, and nothing is kept.
pub async fn device_start(http: &Http, info: &DeviceInfo) -> Result<DeviceGrant, Error> {
    let body = json!({ "name": info.name, "platform": info.platform });
    http.send(Method::POST, &["auth", "device"], &[], None, Some(&body), &[], true).await?.json()
}

#[derive(Debug, Deserialize)]
struct Issued {
    access_token: String,
    refresh_token: String,
    expires_in: u64,
    device_id: String,
    server_id: String,
}

struct Access {
    token: String,
    expires_at: u64,
}

/// One signed-in account on one server. It owns the tokens: the access token lives in memory only, the refresh token and
/// the device key in the secret store (security.md section 5.3). Cheap to share (`Arc`); calls from many tasks at once are
/// fine, and they refresh once between them.
pub struct Connection {
    http: Http,
    server_id: String,
    vault: Vault,
    clock: Arc<dyn Clock>,
    device: DeviceKey,
    /// Held while refreshing, so concurrent calls share one refresh. Two refreshes with one token would look like theft.
    access: tokio::sync::Mutex<Option<Access>>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Rows {
    pub data: Vec<Value>,
    pub next: Option<String>,
}

#[derive(Debug, Clone)]
pub struct ActionOutcome {
    pub status: u16,
    pub body: Value,
    /// The server answered a repeated `Idempotency-Key` with the first answer.
    pub replayed: bool,
}

impl Connection {
    /// Trade a login code for tokens (the last step of sign-in) and keep what must be kept. `server_id` is the one the person
    /// confirmed at discovery; an answer from another server is refused before anything is stored (NXS-SEC-02).
    #[allow(clippy::too_many_arguments)]
    pub async fn sign_in(
        http: Http,
        server_id: &str,
        vault: Vault,
        clock: Arc<dyn Clock>,
        code: &str,
        verifier: &str,
        redirect_uri: &str,
        info: &DeviceInfo,
    ) -> Result<Self, Error> {
        let grant = json!({ "grant_type": "authorization_code", "code": code, "code_verifier": verifier, "redirect_uri": redirect_uri });
        Self::exchange(http, server_id, vault, clock, DeviceKey::generate(), grant, info).await
    }

    /// One poll of a device-code sign-in (`device_start` began it). `key` is the device key made for this sign-in: the same one
    /// for every poll. When the person has approved, the account is kept and returned.
    pub async fn poll_device(
        http: Http,
        server_id: &str,
        vault: Vault,
        clock: Arc<dyn Clock>,
        device_code: &str,
        key: &DeviceKey,
        info: &DeviceInfo,
    ) -> Result<DevicePoll, Error> {
        let grant = json!({ "grant_type": "urn:ietf:params:oauth:grant-type:device_code", "device_code": device_code });
        let device = DeviceKey::from_bytes(&key.to_bytes());
        match Self::exchange(http, server_id, vault, clock, device, grant, info).await {
            Ok(connection) => Ok(DevicePoll::Done(Box::new(connection))),
            Err(Error::Api(ApiError { reason: Some(reason), .. })) if reason == "authorization_pending" => Ok(DevicePoll::Pending),
            Err(Error::Api(ApiError { reason: Some(reason), .. })) if reason == "slow_down" => Ok(DevicePoll::SlowDown),
            Err(other) => Err(other),
        }
    }

    async fn exchange(http: Http, server_id: &str, vault: Vault, clock: Arc<dyn Clock>, device: DeviceKey, grant: Value, info: &DeviceInfo) -> Result<Self, Error> {
        let mut body = grant;
        body["device"] = json!({ "name": info.name, "platform": info.platform, "app_version": info.app_version, "public_key": device.public_key_b64() });
        let reply = http.send(Method::POST, &["auth", "token"], &[], None, Some(&body), &[], false).await?;
        let issued: Issued = reply.json()?;
        check_server(server_id, &issued.server_id)?;
        // shortcut: the vault's calls block the async task for the moment of a keychain call; move them to
        // `spawn_blocking` when a platform crate with a slow keychain exists.
        vault.save_device_key(&device)?;
        vault.save_device_id(&issued.device_id)?;
        vault.save_refresh_token(&issued.refresh_token)?;
        let access = Access { token: issued.access_token, expires_at: clock.now() + issued.expires_in };
        Ok(Self { http, server_id: server_id.to_string(), vault, clock, device, access: tokio::sync::Mutex::new(Some(access)) })
    }

    /// The account of an earlier run: `None` when this profile has no credentials here. The first call refreshes.
    pub fn resume(http: Http, server_id: &str, vault: Vault, clock: Arc<dyn Clock>) -> Result<Option<Self>, Error> {
        let (Some(device), Some(_)) = (vault.device_key()?, vault.refresh_token()?) else { return Ok(None) };
        Ok(Some(Self { http, server_id: server_id.to_string(), vault, clock, device, access: tokio::sync::Mutex::new(None) }))
    }

    pub fn server_id(&self) -> &str {
        &self.server_id
    }

    pub fn device_id(&self) -> Result<Option<String>, Error> {
        Ok(self.vault.device_id()?)
    }

    /// A usable access token. `rejected` is one the server just refused: it is replaced even if it looks fresh.
    async fn bearer(&self, rejected: Option<&str>) -> Result<String, Error> {
        let mut access = self.access.lock().await;
        let now = self.clock.now();
        if let Some(current) = access.as_ref().filter(|a| Some(a.token.as_str()) != rejected && a.expires_at > now + EARLY) {
            return Ok(current.token.clone());
        }
        let refresh = self.vault.refresh_token()?.ok_or(Error::SignedOut)?;
        log::info!("refreshing the access token");
        let body = json!({
            "grant_type": "refresh_token", "refresh_token": refresh,
            "proof": { "timestamp": now, "signature": self.device.sign_refresh(&refresh, now) },
        });
        // No automatic retry: a lost answer would leave the old token spent. The server's grace window covers the next try.
        let issued: Issued = match self.http.send(Method::POST, &["auth", "token"], &[], None, Some(&body), &[], false).await {
            Ok(reply) => reply.json()?,
            Err(Error::Api(ApiError { status: 401, .. })) => {
                log::warn!("the server refused the refresh: signed out");
                self.vault.forget_refresh_token()?;
                *access = None;
                return Err(Error::SignedOut);
            }
            Err(other) => return Err(other),
        };
        check_server(&self.server_id, &issued.server_id)?;
        // The new refresh token is kept before the access token is used, so a crash cannot lose the only copy.
        self.vault.save_refresh_token(&issued.refresh_token)?;
        let token = issued.access_token;
        *access = Some(Access { token: token.clone(), expires_at: self.clock.now() + issued.expires_in });
        Ok(token)
    }

    async fn call(&self, method: Method, segments: &[&str], query: &[(&str, String)], body: Option<&Value>, headers: &[(&str, &str)], retry: bool) -> Result<Reply, Error> {
        let mut rejected: Option<String> = None;
        loop {
            let token = self.bearer(rejected.as_deref()).await?;
            match self.http.send(method.clone(), segments, query, Some(&token), body, headers, retry).await {
                // One more try with a new token; a second refusal means the person must sign in again.
                Err(Error::Api(ApiError { status: 401, .. })) if rejected.is_none() => rejected = Some(token),
                Err(Error::Api(ApiError { status: 401, .. })) => return Err(Error::SignedOut),
                other => return other,
            }
        }
    }

    /// The catalog; `None` when `etag` is still current.
    pub async fn catalog(&self, etag: Option<&str>) -> Result<Option<Catalog>, Error> {
        let headers: Vec<(&str, &str)> = etag.map(|e| ("if-none-match", e)).into_iter().collect();
        let reply = self.call(Method::GET, &["catalog"], &[], None, &headers, true).await?;
        if reply.status == 304 {
            return Ok(None);
        }
        let catalog: Catalog = reply.json()?;
        catalog.validate().map_err(Error::Bad)?;
        Ok(Some(catalog))
    }

    /// A compiled page, as the bytes the server sent (`nexus_page_schema::check` validates them) and its ETag; `None`
    /// when `etag` is still current.
    pub async fn page(&self, id: &str, etag: Option<&str>) -> Result<Option<(Vec<u8>, Option<String>)>, Error> {
        let headers: Vec<(&str, &str)> = etag.map(|e| ("if-none-match", e)).into_iter().collect();
        let reply = self.call(Method::GET, &["pages", id], &[], None, &headers, true).await?;
        Ok((reply.status != 304).then_some((reply.body, reply.etag)))
    }

    /// The rows of one data source of a page. `after` is the `next` of the previous call.
    pub async fn rows(&self, page: &str, source: &str, after: Option<&str>, limit: Option<u32>) -> Result<Rows, Error> {
        let mut query = Vec::new();
        query.extend(after.map(|a| ("after", a.to_string())));
        query.extend(limit.map(|l| ("limit", l.to_string())));
        self.call(Method::GET, &["pages", page, "data", source], &query, None, &[], true).await?.json()
    }

    /// Run a record-write action of a page. A write is retried automatically only with an `Idempotency-Key`: the same key
    /// for a retry of the same write, a new one for a new write.
    pub async fn act(&self, page: &str, action: &str, id: Option<&str>, input: Map<String, Value>, key: Option<&str>) -> Result<ActionOutcome, Error> {
        let mut body = Map::new();
        body.insert("input".into(), Value::Object(input));
        if let Some(id) = id {
            body.insert("id".into(), json!(id));
        }
        let headers: Vec<(&str, &str)> = key.map(|k| ("idempotency-key", k)).into_iter().collect();
        let reply = self.call(Method::POST, &["pages", page, "actions", action], &[], Some(&Value::Object(body)), &headers, key.is_some()).await?;
        Ok(ActionOutcome { status: reply.status, replayed: reply.replayed, body: reply.json()? })
    }

    /// What this person can do first. Works before they are in an organization, when everything else is refused.
    pub async fn start(&self) -> Result<Start, Error> {
        self.call(Method::GET, &["start"], &[], None, &[], true).await?.json()
    }

    /// Join an organization. `by` is `{ "code": … }` or `{ "invitation": … }`. Never repeated by itself: a code works once.
    pub async fn join(&self, by: &Value) -> Result<Entered, Error> {
        self.call(Method::POST, &["start", "join"], &[], Some(by), &[], false).await?.json()
    }

    pub async fn steps(&self, way: &str) -> Result<StartFlow, Error> {
        self.call(Method::GET, &["start", "ways", way], &[], None, &[], true).await?.json()
    }

    pub async fn start_way(&self, way: &str, answers: &serde_json::Map<String, serde_json::Value>) -> Result<Entered, Error> {
        let body = json!({ "answers": answers });
        self.call(Method::POST, &["start", "ways", way], &[], Some(&body), &[], false).await?.json()
    }

    /// This person's devices, as the server lists them.
    pub async fn devices(&self) -> Result<Value, Error> {
        self.call(Method::GET, &["devices"], &[], None, &[], true).await?.json()
    }

    pub async fn remove_device(&self, id: &str) -> Result<(), Error> {
        self.call(Method::DELETE, &["devices", id], &[], None, &[], false).await.map(|_| ())
    }

    /// Sign out. Everything of this profile is deleted here first, and the server is told afterwards on a best-effort basis:
    /// signing out works without a connection (NXS-SEC-32).
    ///
    /// shortcut: a server that could not be told is not told again; queue the revocation for retry with the cache (step 6).
    pub async fn sign_out(self) -> Result<(), Error> {
        // Only a token already in hand: signing out must not need a refresh, which needs the network.
        let token = self.access.lock().await.as_ref().map(|a| a.token.clone());
        self.vault.clear()?;
        if let Some(token) = token {
            let _ = self.http.send(Method::POST, &["auth", "revoke"], &[], Some(&token), Some(&json!({})), &[], false).await;
        }
        Ok(())
    }
}
