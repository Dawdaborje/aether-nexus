//! What the apps drive: one profile (an account on a server), its sign-in, the catalog, pages, their data and their record-write actions.
//! No UI and no Slint. The state is explicit (architecture.md section 4): `NoServer`, `Discovered`, `Active`, `Locked`.
//!
//! shortcut: nothing is cached on disk (the cache is delivery step 6) and the server's address and id are held by the
//! caller (`resume` takes them); the app stores them next to its settings.

use std::collections::HashMap;
use std::sync::Arc;

use nexus_auth::{code_from_callback, DeviceKey, Pkce, Vault};
use nexus_client::{
    device_start, discover, Connection, DeviceGrant, DeviceInfo, DevicePoll, Error, Http, Rows,
};
use nexus_page_schema::{
    check, compat, Action, ClientCaps, DataSource, Page, RecordOp, Violation, Widget,
};
use nexus_cache::{Cache, Key, Scope, Snapshot};
use nexus_page_schema::OfflinePolicy;
use nexus_platform::{Clock, SecretStore};
use nexus_protocol::{Catalog, ClientDescriptor, Entered, SignUp, Start, StartFlow};
use serde_json::{Map, Value};
use url::Url;

/// shortcut: the cache is in memory and capped here (nexus_cache), so offline reads last until the app closes.
const CACHE_BYTES: usize = 8 << 20;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum State {
    NoServer,
    /// Reached and identified, not signed in yet.
    Discovered {
        server_id: String,
    },
    Active {
        server_id: String,
    },
    /// The server refused our credentials: sign in again.
    Locked {
        server_id: String,
    },
}

#[derive(Debug)]
pub enum EngineError {
    Client(Error),
    /// The call does not fit the current state (for example data before sign-in).
    State(&'static str),
    /// The page the server sent is not valid, or is not the one asked for (NXS-SEC-10: the server is not trusted blindly).
    BadPage(Vec<Violation>),
    /// The page needs widgets this build lacks: "update the app".
    NeedsUpdate(Vec<Widget>),
    /// The page does not declare this data source or action, or the action is not a record write.
    Undeclared(String),
    /// An update or delete without a record id.
    MissingId,
}

impl From<Error> for EngineError {
    fn from(error: Error) -> Self {
        Self::Client(error)
    }
}

impl std::fmt::Display for EngineError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Client(e) => write!(f, "{e}"),
            Self::State(m) => write!(f, "{m}"),
            Self::BadPage(v) => write!(f, "the page is not valid ({} problems)", v.len()),
            Self::NeedsUpdate(_) => write!(f, "update the app to open this page"),
            Self::Undeclared(what) => write!(f, "the page does not declare {what}"),
            Self::MissingId => write!(f, "this action needs a record"),
        }
    }
}

impl EngineError {
    /// Signed in, but in no organization yet: only `start` and what follows from it work.
    pub fn no_organization(&self) -> bool {
        matches!(self, Self::Client(Error::Api(e)) if e.reason.as_deref() == Some("no_organization"))
    }
}

impl std::error::Error for EngineError {}

/// A sign-in under way: open `url` in the system browser, then give the address it returns to to `complete_sign_in`.
#[derive(Debug, Clone)]
pub struct SignIn {
    pub url: Url,
}

/// A device-code sign-in under way (for a machine with no usable browser): show `user_code`, tell the person to open `url` on
/// another device, and call `poll_device_sign_in` every `interval` seconds until it says `Done` or `expires_in` runs out.
#[derive(Debug, Clone)]
pub struct DeviceSignIn {
    pub user_code: String,
    pub url: Url,
    pub interval: u64,
    pub expires_in: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeviceStatus {
    /// The person has not decided yet.
    Pending,
    /// Wait longer between polls (add a few seconds to the interval).
    SlowDown,
    Done,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Joining {
    Code(String),
    Listed(String),
}

/// A page ready to render. Device actions this build lacks are listed: show them disabled.
#[derive(Debug, Clone)]
pub struct Opened {
    pub page: Page,
    pub missing_devices: Vec<nexus_page_schema::DeviceKind>,
}

pub struct Engine {
    descriptor: ClientDescriptor,
    caps: ClientCaps,
    info: DeviceInfo,
    store: Arc<dyn SecretStore>,
    /// Whose sign-in this engine keeps. Another profile needs another engine, so pages and cached rows never mix.
    profile: String,
    clock: Arc<dyn Clock>,
    state: State,
    http: Option<Http>,
    pending: Option<(Pkce, String)>,
    device_pending: Option<(DeviceGrant, DeviceKey)>,
    connection: Option<Connection>,
    catalog_etag: Option<String>,
    sign_up: Option<SignUp>,
    pages: HashMap<String, (Page, Option<String>)>,
    cache: Cache,
}

impl Engine {
    pub fn new(
        descriptor: ClientDescriptor,
        caps: ClientCaps,
        info: DeviceInfo,
        store: Arc<dyn SecretStore>,
        profile: impl Into<String>,
        clock: Arc<dyn Clock>,
    ) -> Self {
        Self {
            descriptor,
            caps,
            info,
            store,
            profile: profile.into(),
            clock,
            state: State::NoServer,
            http: None,
            pending: None,
            device_pending: None,
            connection: None,
            catalog_etag: None,
            sign_up: None,
            pages: HashMap::new(),
            cache: Cache::new(CACHE_BYTES),
        }
    }

    fn vault(&self, server_id: &str) -> Result<Vault, EngineError> {
        Ok(Vault::new(self.store.clone(), server_id, &self.profile).map_err(Error::from)?)
    }

    pub fn state(&self) -> &State {
        &self.state
    }

    /// Reach a server a person typed in. Nothing is stored; the app shows the server's id for the person to confirm.
    pub async fn add_server(&mut self, address: &str) -> Result<String, EngineError> {
        let http = Http::new(address, self.descriptor.clone())?;
        let found = discover(&http).await?;
        let server_id = found.server_id;
        self.sign_up = found.sign_up;
        (self.http, self.connection, self.pending, self.device_pending) =
            (Some(http), None, None, None);
        // What was held came from the last connection: keeping the ETag would turn the next catalog into "unchanged".
        (self.pages, self.catalog_etag) = (HashMap::new(), None);
        self.state = State::Discovered {
            server_id: server_id.clone(),
        };
        log::info!("reached server {server_id}");
        Ok(server_id)
    }

    /// What the server in use offers someone new; `None` when nobody can sign up there.
    pub fn sign_up(&self) -> Option<&SignUp> {
        self.sign_up.as_ref()
    }

    /// What the person can do first, or add later.
    pub async fn start(&mut self) -> Result<Start, EngineError> {
        let result = self.connection()?.start().await;
        self.watch(result)
    }

    /// Use an invitation: its code, or the id of one that `start` listed.
    pub async fn join(&mut self, by: Joining) -> Result<Entered, EngineError> {
        let by = match by {
            Joining::Code(code) => serde_json::json!({ "code": code }),
            Joining::Listed(id) => serde_json::json!({ "invitation": id }),
        };
        let result = self.connection()?.join(&by).await;
        self.watch(result)
    }

    /// What is asked on one way of starting.
    pub async fn steps(&mut self, way: &str) -> Result<StartFlow, EngineError> {
        let result = self.connection()?.steps(way).await;
        self.watch(result)
    }

    /// Start an organization of one's own.
    pub async fn start_way(&mut self, way: &str, answers: &serde_json::Map<String, serde_json::Value>) -> Result<Entered, EngineError> {
        let result = self.connection()?.start_way(way, answers).await;
        self.watch(result)
    }

    /// Start the sign-in. `redirect_uri` is where the browser returns (the loopback listener or `myaether://callback`).
    ///
    /// The web app is always mounted at `/web` (the server's router and the web build both fix it), so the page is
    /// `<address>/web/nexus/connect`; an address with a path prefix (behind a proxy) keeps its prefix.
    pub fn begin_sign_in(&mut self, redirect_uri: &str) -> Result<SignIn, EngineError> {
        let (State::Discovered { .. } | State::Locked { .. }, Some(http)) =
            (&self.state, &self.http)
        else {
            return Err(EngineError::State("add a server first"));
        };
        let pkce = Pkce::new();
        let mut url = http.base().clone();
        url.path_segments_mut()
            .map_err(|_| EngineError::State("bad address"))?
            .pop_if_empty()
            .extend(["web", "nexus", "connect"]);
        url.query_pairs_mut()
            .append_pair("code_challenge", &pkce.challenge)
            .append_pair("redirect_uri", redirect_uri)
            .append_pair("state", &pkce.state);
        self.pending = Some((pkce, redirect_uri.to_string()));
        Ok(SignIn { url })
    }

    /// The browser came back. Anything that is not our own sign-in's answer is refused and leaves the sign-in open.
    pub async fn complete_sign_in(&mut self, callback: &str) -> Result<(), EngineError> {
        let server_id = match &self.state {
            State::Discovered { server_id } | State::Locked { server_id } => server_id.clone(),
            _ => return Err(EngineError::State("no sign-in under way")),
        };
        let (Some(http), Some((pkce, redirect))) = (self.http.clone(), self.pending.as_ref())
        else {
            return Err(EngineError::State("no sign-in under way"));
        };
        let code = code_from_callback(callback, redirect, &pkce.state).map_err(Error::from)?;
        let connection = Connection::sign_in(
            http,
            &server_id,
            self.vault(&server_id)?,
            self.clock.clone(),
            &code,
            &pkce.verifier,
            redirect,
            &self.info,
        )
        .await?;
        (self.connection, self.pending, self.state) =
            (Some(connection), None, State::Active { server_id });
        log::info!("signed in (browser)");
        Ok(())
    }

    /// Start a device-code sign-in: no browser on this machine. Show the code and address to the person.
    pub async fn begin_device_sign_in(&mut self) -> Result<DeviceSignIn, EngineError> {
        let (State::Discovered { .. } | State::Locked { .. }, Some(http)) =
            (&self.state, &self.http)
        else {
            return Err(EngineError::State("add a server first"));
        };
        let grant = device_start(http, &self.info).await?;
        let mut url = http.base().clone();
        // The server's path starts at its own root; an address with a prefix (behind a proxy) keeps it.
        let prefix = url.path().trim_end_matches('/').to_string();
        url.set_path(&format!("{prefix}{}", grant.verification_path));
        url.query_pairs_mut()
            .append_pair("user_code", &grant.user_code);
        let shown = DeviceSignIn {
            user_code: grant.user_code.clone(),
            url,
            interval: grant.interval,
            expires_in: grant.expires_in,
        };
        self.device_pending = Some((grant, DeviceKey::generate()));
        Ok(shown)
    }

    /// Ask whether the person has approved. `Done` means the app is signed in (`Active`). A refusal or an expired code is an
    /// error, and the sign-in must be started again.
    pub async fn poll_device_sign_in(&mut self) -> Result<DeviceStatus, EngineError> {
        let server_id = match &self.state {
            State::Discovered { server_id } | State::Locked { server_id } => server_id.clone(),
            _ => return Err(EngineError::State("no sign-in under way")),
        };
        let (Some(http), Some((grant, key))) = (self.http.clone(), self.device_pending.as_ref())
        else {
            return Err(EngineError::State("no sign-in under way"));
        };
        let polled = Connection::poll_device(
            http,
            &server_id,
            self.vault(&server_id)?,
            self.clock.clone(),
            &grant.device_code,
            key,
            &self.info,
        )
        .await;
        match polled {
            Ok(DevicePoll::Pending) => Ok(DeviceStatus::Pending),
            Ok(DevicePoll::SlowDown) => Ok(DeviceStatus::SlowDown),
            Ok(DevicePoll::Done(connection)) => {
                (self.connection, self.device_pending, self.state) =
                    (Some(*connection), None, State::Active { server_id });
                log::info!("signed in (device code)");
                Ok(DeviceStatus::Done)
            }
            Err(error) => {
                // Refused, or ran out: this code is no use any more. A broken connection leaves it, to ask again.
                let spent = matches!(&error, Error::Api(e) if matches!(e.reason.as_deref(), Some("access_denied" | "expired_token")));
                if spent {
                    self.device_pending = None;
                }
                Err(error.into())
            }
        }
    }

    /// A later run: pick up the account of a server the app already knows. `server_id` must match what the server says
    /// now (NXS-SEC-02). `Ok(false)`: no credentials here, so the person signs in.
    pub async fn resume(&mut self, address: &str, server_id: &str) -> Result<bool, EngineError> {
        let found = self.add_server(address).await?;
        nexus_auth::check_server(server_id, &found).map_err(Error::from)?;
        let http = self.http.clone().expect("set by add_server");
        match Connection::resume(http, server_id, self.vault(server_id)?, self.clock.clone())? {
            Some(connection) => {
                (self.connection, self.state) =
                    (Some(connection), State::Active { server_id: found });
                Ok(true)
            }
            None => Ok(false),
        }
    }

    fn connection(&self) -> Result<&Connection, EngineError> {
        match (&self.state, &self.connection) {
            (State::Active { .. }, Some(c)) => Ok(c),
            _ => Err(EngineError::State("sign in first")),
        }
    }

    /// Every call that reaches the server comes through here: a refusal of our credentials locks the app.
    fn watch<T>(&mut self, result: Result<T, Error>) -> Result<T, EngineError> {
        if let (Err(Error::SignedOut), State::Active { server_id }) = (&result, &self.state) {
            log::warn!("credentials refused: the app is locked");
            self.state = State::Locked {
                server_id: server_id.clone(),
            };
            self.connection = None;
        }
        result.map_err(Into::into)
    }

    /// The catalog; `None` when nothing changed since the last call.
    pub async fn catalog(&mut self) -> Result<Option<Catalog>, EngineError> {
        let result = self
            .connection()?
            .catalog(self.catalog_etag.as_deref())
            .await;
        let catalog = self.watch(result)?;
        if let Some(c) = &catalog {
            self.catalog_etag = Some(c.etag.clone());
        }
        Ok(catalog)
    }

    /// Fetch, validate and open a page. A page that fails validation, or is not the one asked for, is refused whole.
    pub async fn open_page(&mut self, id: &str) -> Result<Opened, EngineError> {
        let known = self.pages.get(id).and_then(|(_, etag)| etag.clone());
        let result = self.connection()?.page(id, known.as_deref()).await;
        // A 304 (`None`) leaves the copy held, which is current.
        if let Some((bytes, etag)) = self.watch(result)? {
            {
                let page = check(&bytes).map_err(|v| {
                    log::warn!("page {id} is not valid: {}", v.iter().map(|x| x.code).collect::<Vec<_>>().join(", "));
                    EngineError::BadPage(v)
                })?;
                if page.id != id {
                    return Err(EngineError::BadPage(vec![Violation {
                        code: "wrong_page",
                        path: "id".into(),
                        message: "the server sent another page".into(),
                    }]));
                }
                self.pages.insert(id.to_string(), (page, etag));
            }
        }
        let page = self.pages[id].0.clone();
        let c = compat(&page, &self.caps);
        if !c.can_open() {
            log::info!("page {id} needs widgets this build lacks: {:?}", c.missing_widgets);
            return Err(EngineError::NeedsUpdate(c.missing_widgets));
        }
        Ok(Opened {
            page,
            missing_devices: c.missing_devices,
        })
    }

    fn opened(&self, id: &str) -> Result<&Page, EngineError> {
        self.pages
            .get(id)
            .map(|(p, _)| p)
            .ok_or(EngineError::State("open the page first"))
    }

    /// Rows of a data source the opened page declares (and no other).
    pub async fn rows(
        &mut self,
        page: &str,
        source: &str,
        after: Option<&str>,
    ) -> Result<Rows, EngineError> {
        let limit = match self.opened(page)?.data.iter().find(|d| d.id() == source) {
            Some(DataSource::Record { page_size, .. }) => Some(*page_size),
            Some(_) => None,
            None => {
                return Err(EngineError::Undeclared(format!(
                    "the data source {source:?}"
                )))
            }
        };
        let result = self.connection()?.rows(page, source, after, limit).await;
        self.watch(result)
    }

    /// Like `rows`, for the first page of a source, and works offline for a page whose policy is `read`: a fresh answer is
    /// kept, and when the server cannot be reached the last one is returned with the time it was fetched (`Some`). A denial
    /// removes the page's snapshots, so a refused page is never served from the cache (architecture.md section 10).
    pub async fn rows_or_stale(
        &mut self,
        page: &str,
        source: &str,
    ) -> Result<(Rows, Option<u64>), EngineError> {
        let State::Active { server_id } = self.state.clone() else {
            return Err(EngineError::State("sign in first"));
        };
        let (scope, now) = (Scope(server_id), self.clock.now());
        let key = Key { page: page.into(), source: source.into(), params_hash: String::new() };
        let cached = self.opened(page)?.offline.policy == OfflinePolicy::Read;
        match self.rows(page, source, None).await {
            Ok(rows) => {
                if cached {
                    let body = serde_json::to_vec(&serde_json::json!({ "data": rows.data, "next": rows.next }));
                    let snap = Snapshot { body: body.unwrap_or_default(), etag: None, fetched_at: now };
                    self.cache.put(&scope, key, snap, None, now);
                }
                Ok((rows, None))
            }
            Err(EngineError::Client(Error::Network(m))) if cached => {
                let snap = self.cache.get(&scope, &key, now);
                match snap.and_then(|s| Some((serde_json::from_slice(&s.body).ok()?, s.fetched_at))) {
                    Some((rows, at)) => {
                        log::info!("offline: serving cached rows of {page}/{source} from {at}");
                        Ok((rows, Some(at)))
                    }
                    None => {
                        log::info!("offline and nothing cached for {page}/{source}");
                        Err(EngineError::Client(Error::Network(m)))
                    }
                }
            }
            Err(e) => {
                if matches!(&e, EngineError::Client(Error::Api(a)) if a.status == 403 || a.status == 404) {
                    log::info!("access to {page} refused: its cached rows are removed");
                    self.cache.forget_page(&scope, page);
                }
                Err(e)
            }
        }
    }

    /// Run a record-write action the opened page declares. The idempotency key is made here, so a retry inside the call
    /// repeats one write, never two. `id` is the record for an update or delete.
    pub async fn invoke(
        &mut self,
        page: &str,
        action: &str,
        id: Option<&str>,
        input: Map<String, Value>,
    ) -> Result<(u16, Value), EngineError> {
        let op = match self.opened(page)?.actions.iter().find(|a| a.id() == action) {
            Some(Action::Invoke {
                operation: Some(op),
                ..
            }) => *op,
            _ => {
                return Err(EngineError::Undeclared(format!(
                    "a record write {action:?}"
                )))
            }
        };
        if op != RecordOp::Create && id.is_none() {
            return Err(EngineError::MissingId);
        }
        let key = format!("nx-{:032x}", rand::random::<u128>());
        let result = self
            .connection()?
            .act(page, action, id, input, Some(&key))
            .await;
        let outcome = self.watch(result)?;
        Ok((outcome.status, outcome.body))
    }

    /// Sign out: local credentials are gone whatever the server says. The server stays known (`Discovered`).
    pub async fn sign_out(&mut self) -> Result<(), EngineError> {
        if let State::Active { server_id } | State::Locked { server_id } = &self.state {
            self.cache.delete_scope(&Scope(server_id.clone())); // before anything can fail: local data goes regardless
            log::info!("signing out: local data removed");
        }
        if let (Some(connection), State::Active { server_id } | State::Locked { server_id }) =
            (self.connection.take(), self.state.clone())
        {
            connection.sign_out().await?;
            self.state = State::Discovered { server_id };
        } else if let State::Locked { server_id } = self.state.clone() {
            self.vault(&server_id)?.clear().map_err(Error::from)?;
            self.state = State::Discovered { server_id };
        }
        (self.pages, self.catalog_etag) = (HashMap::new(), None);
        Ok(())
    }
}
