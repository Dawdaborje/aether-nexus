use std::collections::{BTreeMap, HashMap, VecDeque};
use std::sync::{Arc, Mutex};

use axum::{
    extract::{Path, Query, State as Extract},
    http::{HeaderMap, HeaderValue, StatusCode},
    response::{IntoResponse, Response},
    routing::{delete, get, post},
    Json, Router,
};
use base64::{engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD}, Engine};
use ed25519_dalek::{Signature, VerifyingKey};
use nexus_platform::Clock;
use rand::RngCore;
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};

const GRACE: u64 = 30;
const SKEW: u64 = 60;

struct Family {
    device: String,
    current: String,
    previous: Option<(String, u64)>,
    revoked: bool,
}

/// What a test may look at and change.
pub struct State {
    pub server_id: String,
    pub access_ttl: u64,
    pub catalog: Value,
    /// Compiled pages by id.
    pub pages: BTreeMap<String, Value>,
    /// Rows by (page id, source id).
    pub rows: BTreeMap<(String, String), Vec<Value>>,
    /// Requests seen, as `"GET /catalog"`.
    pub hits: BTreeMap<String, u32>,
    /// Answers forced on the next authenticated requests, as (status, Retry-After).
    pub fail: VecDeque<(u16, Option<u64>)>,
    /// Record writes received: `{ page, action, id, input }`.
    pub writes: Vec<Value>,
    /// What discovery says about signing up.
    pub sign_up: Option<Value>,
    /// The signed-in person is in an organization.
    pub in_organization: bool,
    /// What joining or starting a business answers as `next`.
    pub next: String,
    codes: HashMap<String, (String, String)>,
    /// Device-code sign-ins by device code: (user code, decision: None pending, Some(true) approved, Some(false) refused).
    devices: HashMap<String, (String, Option<bool>)>,
    keys: HashMap<String, VerifyingKey>,
    families: HashMap<String, Family>,
    access: HashMap<String, (String, u64)>,
    idempotent: HashMap<String, (u16, Value)>,
    clock: Arc<dyn Clock>,
    counter: u64,
}

type Shared = Arc<Mutex<State>>;

pub struct FakeServer {
    pub url: String,
    state: Shared,
    task: tokio::task::JoinHandle<()>,
}

impl Drop for FakeServer {
    fn drop(&mut self) {
        self.task.abort();
    }
}

fn random(prefix: &str) -> String {
    let mut bytes = [0u8; 16];
    rand::rngs::OsRng.fill_bytes(&mut bytes);
    format!("{prefix}{}", bytes.iter().map(|b| format!("{b:02x}")).collect::<String>())
}

fn hash(text: &str) -> String {
    Sha256::digest(text.as_bytes()).iter().map(|b| format!("{b:02x}")).collect()
}

fn failure(status: u16, retry_after: Option<u64>, message: &str) -> Response {
    let code = match status {
        401 => "unauthenticated",
        403 => "denied",
        404 => "not_found",
        409 => "conflict",
        400 | 422 => "invalid",
        429 => "rate_limited",
        503 => "maintenance",
        _ => "server_error",
    };
    let mut response = (StatusCode::from_u16(status).unwrap(), Json(json!({ "error": { "code": code, "message": message, "request_id": "req_fake" } }))).into_response();
    if let Some(seconds) = retry_after {
        response.headers_mut().insert("retry-after", HeaderValue::from(seconds));
    }
    response
}

fn failure_reason(status: u16, reason: &str) -> Response {
    let code = if status == 403 { "denied" } else { "invalid" };
    (StatusCode::from_u16(status).unwrap(), Json(json!({ "error": { "code": code, "message": reason, "request_id": "req_fake", "reason": reason } }))).into_response()
}

async fn device_start(Extract(state): Extract<Shared>, Json(body): Json<Value>) -> Response {
    count(&state, "POST /auth/device");
    if body["name"].as_str().unwrap_or("").is_empty() {
        return failure(400, None, "name and platform are required");
    }
    let mut s = state.lock().unwrap();
    let (device_code, user_code) = (random("aec_"), format!("BCDF-{:04}", s.devices.len()));
    s.devices.insert(device_code.clone(), (user_code.clone(), None));
    Json(json!({ "device_code": device_code, "user_code": user_code, "verification_path": "/web/nexus/device", "expires_in": 600, "interval": 5 })).into_response()
}

impl State {
    /// Revoke every device, as if the person removed them all.
    pub fn revoke_all(&mut self) {
        for f in self.families.values_mut() {
            f.revoked = true;
        }
    }
}

impl FakeServer {
    pub async fn start(clock: Arc<dyn Clock>) -> Self {
        let state = Arc::new(Mutex::new(State {
            server_id: "srv_fake".into(),
            access_ttl: 600,
            catalog: json!({ "etag": "\"cat-1\"", "groups": [], "pages": [], "unavailable": [] }),
            pages: BTreeMap::new(),
            rows: BTreeMap::new(),
            hits: BTreeMap::new(),
            fail: VecDeque::new(),
            writes: Vec::new(),
            sign_up: None,
            in_organization: true,
            next: "open".into(),
            codes: HashMap::new(),
            devices: HashMap::new(),
            keys: HashMap::new(),
            families: HashMap::new(),
            access: HashMap::new(),
            idempotent: HashMap::new(),
            clock,
            counter: 0,
        }));
        let api = Router::new()
            .route("/discovery", get(discovery))
            .route("/redirect", get(|| async { (StatusCode::FOUND, [("location", "/api/nexus/v1/discovery")]).into_response() }))
            .route("/auth/token", post(token))
            .route("/auth/device", post(device_start))
            .route("/auth/revoke", post(revoke))
            .route("/start", get(start))
            .route("/start/join", post(join))
            .route("/start/ways/business", get(steps).post(start_way))
            .route("/catalog", get(catalog))
            .route("/pages/{id}", get(page))
            .route("/pages/{id}/data/{source}", get(rows))
            .route("/pages/{id}/actions/{action}", post(act))
            .route("/devices", get(devices))
            .route("/devices/{id}", delete(remove_device));
        let app = Router::new().nest("/api/nexus/v1", api).with_state(state.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let task = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        Self { url, state, task }
    }

    /// Change or read the state.
    pub fn with<R>(&self, f: impl FnOnce(&mut State) -> R) -> R {
        f(&mut self.state.lock().unwrap())
    }

    pub fn hits(&self, request: &str) -> u32 {
        self.with(|s| s.hits.get(request).copied().unwrap_or(0))
    }

    /// What the browser step does: a login code for this PKCE challenge and return address.
    pub fn issue_code(&self, challenge: &str, redirect_uri: &str) -> String {
        self.with(|s| {
            let code = random("aec_");
            s.codes.insert(code.clone(), (challenge.to_string(), redirect_uri.to_string()));
            code
        })
    }

    /// What the person does on the server's page: approve (or refuse) the app that shows this short code.
    pub fn decide_device(&self, user_code: &str, approve: bool) -> bool {
        self.with(|s| s.devices.values_mut().find(|(code, _)| code == user_code).map(|d| d.1 = Some(approve)).is_some())
    }

    /// The refresh token the server holds as current for a device (so a test can replay an old one).
    pub fn current_refresh(&self, device: &str) -> Option<String> {
        self.with(|s| s.families.get(device).map(|f| f.current.clone()))
    }

    /// Forget every access token, as if they had all expired.
    pub fn expire_access_tokens(&self) {
        self.with(|s| s.access.clear());
    }
}

fn count(state: &Shared, key: &str) {
    *state.lock().unwrap().hits.entry(key.to_string()).or_default() += 1;
}

/// Who is calling, or the answer to send instead (a forced failure, or no valid token).
fn authed(state: &Shared, headers: &HeaderMap) -> Result<String, Response> {
    let mut s = state.lock().unwrap();
    if let Some((status, retry_after)) = s.fail.pop_front() {
        return Err(failure(status, retry_after, "forced by the test"));
    }
    let token = headers.get("authorization").and_then(|v| v.to_str().ok()).and_then(|v| v.strip_prefix("Bearer ")).unwrap_or("");
    let now = s.clock.now();
    let found = s.access.get(token).filter(|(_, expires)| *expires > now).map(|(device, _)| device.clone());
    match found {
        Some(device) if s.families.get(&device).is_some_and(|f| !f.revoked) => Ok(device),
        _ => Err(failure(401, None, "sign in again")),
    }
}

async fn discovery(Extract(state): Extract<Shared>) -> Response {
    count(&state, "GET /discovery");
    let s = state.lock().unwrap();
    let mut found = json!({ "server_id": s.server_id, "protocol_min": 1, "protocol_max": 1, "auth_methods": ["authorization_code_pkce", "device_code"], "min_client_versions": {}, "organizations_selectable": false, "server_time": "2026-12-06T00:00:00Z" });
    if let Some(sign_up) = &s.sign_up {
        found["sign_up"] = sign_up.clone();
    }
    Json(found).into_response()
}

async fn start(Extract(state): Extract<Shared>, headers: HeaderMap) -> Response {
    count(&state, "GET /start");
    if let Err(response) = authed(&state, &headers) {
        return response;
    }
    let s = state.lock().unwrap();
    let ways = json!([{ "id": "business", "label": "Run a business", "words": "", "icon": "", "to": "organization" }, { "id": "join", "label": "Join", "to": "join" }]);
    Json(json!({ "has_organization": s.in_organization, "ways": ways, "invitations": [
        { "id": "i1", "org_db": "acme", "organization": "Acme", "role": "clerk", "role_label": "Clerk", "expires_at": "2026-12-31T00:00:00Z" }
    ] })).into_response()
}

fn entered(state: &Shared, id: &str, name: &str) -> Response {
    let mut s = state.lock().unwrap();
    s.in_organization |= s.next == "open";
    Json(json!({ "organization": { "id": id, "name": name }, "next": s.next, "apps_failed": false })).into_response()
}

/// `GOOD` is the one code that works.
async fn join(Extract(state): Extract<Shared>, headers: HeaderMap, Json(body): Json<Value>) -> Response {
    count(&state, "POST /start/join");
    match authed(&state, &headers) {
        Ok(_) if body == json!({ "code": "GOOD" }) || body == json!({ "invitation": "i1" }) => entered(&state, "acme", "Acme"),
        Ok(_) => failure(400, None, "This invitation does not work."),
        Err(response) => response,
    }
}

async fn steps(Extract(state): Extract<Shared>, headers: HeaderMap) -> Response {
    match authed(&state, &headers) {
        Ok(_) => Json(json!({ "submit": "Create", "steps": [{ "id": "about", "title": "Yours", "fields": [{ "id": "name", "label": "Name", "type": "text", "required": true }] }] })).into_response(),
        Err(response) => response,
    }
}

async fn start_way(Extract(state): Extract<Shared>, headers: HeaderMap, Json(body): Json<Value>) -> Response {
    match authed(&state, &headers) {
        Ok(_) => {
            let name = body["answers"]["name"].as_str().unwrap_or_default().to_string();
            state.lock().unwrap().writes.push(body);
            entered(&state, &name.to_lowercase(), &name)
        }
        Err(response) => response,
    }
}

fn issue(s: &mut State, device: &str) -> Value {
    let (access, refresh) = (random("aen_"), random("aer_"));
    let expires = s.clock.now() + s.access_ttl;
    s.access.insert(access.clone(), (device.to_string(), expires));
    let family = s.families.get_mut(device).unwrap();
    family.previous = Some((std::mem::replace(&mut family.current, refresh.clone()), s.clock.now()));
    json!({ "token_type": "Bearer", "access_token": access, "refresh_token": refresh, "expires_in": s.access_ttl, "device_id": device, "server_id": s.server_id })
}

/// A new device from the key in the request, signed in.
fn register(s: &mut State, body: &Value) -> Response {
    let key = body["device"]["public_key"].as_str().and_then(|k| STANDARD.decode(k).ok()).and_then(|k| <[u8; 32]>::try_from(k).ok()).and_then(|k| VerifyingKey::from_bytes(&k).ok());
    let Some(key) = key.filter(|k| !k.is_weak()) else { return failure(400, None, "that device key cannot be used") };
    let device = random("dev_");
    s.keys.insert(device.clone(), key);
    s.families.insert(device.clone(), Family { device: device.clone(), current: String::new(), previous: None, revoked: false });
    Json(issue(s, &device)).into_response()
}

async fn token(Extract(state): Extract<Shared>, Json(body): Json<Value>) -> Response {
    count(&state, "POST /auth/token");
    let mut s = state.lock().unwrap();
    let text = |v: &Value, k: &str| v.get(k).and_then(Value::as_str).map(str::to_string);
    let refused = |message: &str| failure(400, None, message);
    match text(&body, "grant_type").as_deref() {
        Some("authorization_code") => {
            let Some((challenge, redirect)) = text(&body, "code").and_then(|c| s.codes.remove(&c)) else { return refused("the sign-in could not be completed") };
            let verifier = text(&body, "code_verifier").unwrap_or_default();
            if URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes())) != challenge || text(&body, "redirect_uri").as_deref() != Some(redirect.as_str()) {
                return refused("the sign-in could not be completed");
            }
            register(&mut s, &body)
        }
        Some("urn:ietf:params:oauth:grant-type:device_code") => {
            let Some(code) = text(&body, "device_code") else { return refused("the sign-in could not be completed") };
            match s.devices.get(&code).map(|(_, decision)| *decision) {
                None => failure_reason(400, "expired_token"),
                Some(None) => failure_reason(400, "authorization_pending"),
                Some(Some(false)) => failure_reason(403, "access_denied"),
                Some(Some(true)) => {
                    s.devices.remove(&code);
                    register(&mut s, &body)
                }
            }
        }
        Some("refresh_token") => {
            let presented = text(&body, "refresh_token").unwrap_or_default();
            let now = s.clock.now();
            let found = s.families.values().find(|f| f.current == presented || f.previous.as_ref().is_some_and(|(p, _)| *p == presented)).map(|f| (f.device.clone(), f.current == presented, f.revoked));
            let Some((device, is_current, revoked)) = found.filter(|(_, _, revoked)| !revoked) else { return failure(401, None, "sign in again") };
            let _ = revoked;
            let (timestamp, signature) = (body["proof"]["timestamp"].as_u64().unwrap_or(0), body["proof"]["signature"].as_str().and_then(|v| STANDARD.decode(v).ok()).and_then(|v| Signature::from_slice(&v).ok()));
            let message = format!("nexus-refresh:{}:{timestamp}", hash(&presented));
            let proven = signature.is_some_and(|sig| s.keys[&device].verify_strict(message.as_bytes(), &sig).is_ok()) && timestamp.abs_diff(now) <= SKEW;
            if !proven {
                return failure(401, None, "sign in again");
            }
            if !is_current {
                // An older token: inside the grace window it is a lost answer; after it, a copy of the app's state.
                let (_, at) = s.families[&device].previous.clone().unwrap();
                if now.saturating_sub(at) > GRACE {
                    s.families.get_mut(&device).unwrap().revoked = true;
                }
                return failure(401, None, "sign in again");
            }
            Json(issue(&mut s, &device)).into_response()
        }
        _ => failure(422, None, "unknown grant type"),
    }
}

async fn revoke(Extract(state): Extract<Shared>, headers: HeaderMap) -> Response {
    count(&state, "POST /auth/revoke");
    match authed(&state, &headers) {
        Ok(device) => {
            state.lock().unwrap().families.get_mut(&device).unwrap().revoked = true;
            Json(json!({})).into_response()
        }
        Err(response) => response,
    }
}

/// `200` with the ETag, or `304` when the caller's `If-None-Match` is it.
fn conditional(headers: &HeaderMap, etag: &str, body: Value) -> Response {
    let same = headers.get("if-none-match").and_then(|v| v.to_str().ok()).is_some_and(|v| v == etag);
    let mut response = if same { StatusCode::NOT_MODIFIED.into_response() } else { Json(body).into_response() };
    response.headers_mut().insert("etag", HeaderValue::from_str(etag).unwrap());
    response
}

async fn catalog(Extract(state): Extract<Shared>, headers: HeaderMap) -> Response {
    count(&state, "GET /catalog");
    if let Err(response) = authed(&state, &headers) {
        return response;
    }
    if !state.lock().unwrap().in_organization {
        return failure_reason(403, "no_organization");
    }
    let body = state.lock().unwrap().catalog.clone();
    let etag = body["etag"].as_str().unwrap_or("\"none\"").to_string();
    conditional(&headers, &etag, body)
}

async fn page(Extract(state): Extract<Shared>, Path(id): Path<String>, headers: HeaderMap) -> Response {
    count(&state, "GET /pages/{id}");
    if let Err(response) = authed(&state, &headers) {
        return response;
    }
    let found = state.lock().unwrap().pages.get(&id).cloned();
    match found {
        Some(page) => conditional(&headers, &format!("\"{}\"", page["revision"].as_str().unwrap_or("0")), page),
        None => failure(404, None, "no such page"),
    }
}

async fn rows(Extract(state): Extract<Shared>, Path((id, source)): Path<(String, String)>, Query(query): Query<HashMap<String, String>>, headers: HeaderMap) -> Response {
    count(&state, "GET /pages/{id}/data/{source}");
    if let Err(response) = authed(&state, &headers) {
        return response;
    }
    let all = state.lock().unwrap().rows.get(&(id, source)).cloned();
    let Some(all) = all else { return failure(404, None, "no such data source") };
    let limit = query.get("limit").and_then(|l| l.parse::<usize>().ok()).unwrap_or(50).min(200);
    let start = query.get("after").map_or(0, |after| all.iter().position(|r| r["id"] == after.as_str()).map_or(all.len(), |i| i + 1));
    let slice: Vec<&Value> = all.iter().skip(start).take(limit).collect();
    let next = (start + slice.len() < all.len()).then(|| slice.last().map(|r| r["id"].clone())).flatten();
    Json(json!({ "data": slice, "next": next })).into_response()
}

async fn act(Extract(state): Extract<Shared>, Path((page, action)): Path<(String, String)>, headers: HeaderMap, Json(body): Json<Value>) -> Response {
    count(&state, "POST /pages/{id}/actions/{action}");
    if let Err(response) = authed(&state, &headers) {
        return response;
    }
    let mut s = state.lock().unwrap();
    let key = headers.get("idempotency-key").and_then(|v| v.to_str().ok()).map(|k| format!("{k}|{page}/{action}|{body}"));
    if let Some((status, saved)) = key.as_ref().and_then(|k| s.idempotent.get(k)).cloned() {
        let mut response = (StatusCode::from_u16(status).unwrap(), Json(saved)).into_response();
        response.headers_mut().insert("idempotent-replayed", HeaderValue::from_static("true"));
        return response;
    }
    let input = body["input"].as_object().cloned().unwrap_or_default();
    if input.get("title").and_then(Value::as_str) == Some("invalid") {
        return failure(422, None, "that title is not allowed");
    }
    s.counter += 1;
    let id = body["id"].as_str().map_or_else(|| format!("rec:{}", s.counter), str::to_string);
    let mut record: Map<String, Value> = input.clone();
    record.insert("id".into(), json!(id));
    s.writes.push(json!({ "page": page, "action": action, "id": body["id"], "input": input }));
    let answer = json!({ "data": record });
    if let Some(key) = key {
        s.idempotent.insert(key, (201, answer.clone()));
    }
    (StatusCode::CREATED, Json(answer)).into_response()
}

async fn devices(Extract(state): Extract<Shared>, headers: HeaderMap) -> Response {
    count(&state, "GET /devices");
    match authed(&state, &headers) {
        Ok(device) => Json(json!({ "devices": [{ "id": device, "name": "fake" }], "current": device })).into_response(),
        Err(response) => response,
    }
}

async fn remove_device(Extract(state): Extract<Shared>, Path(id): Path<String>, headers: HeaderMap) -> Response {
    count(&state, "DELETE /devices/{id}");
    match authed(&state, &headers) {
        Ok(_) => match state.lock().unwrap().families.get_mut(&id) {
            Some(family) => {
                family.revoked = true;
                Json(json!({ "removed": id })).into_response()
            }
            None => failure(404, None, "no such device"),
        },
        Err(response) => response,
    }
}
