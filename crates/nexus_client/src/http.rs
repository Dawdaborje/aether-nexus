use std::time::Duration;

use nexus_protocol::{ClientDescriptor, Discovery, ErrorCode, ErrorEnvelope, Negotiation, API_PREFIX};
use reqwest::Method;
use serde_json::Value;
use url::{Host, Url};

use crate::{ApiError, Error};

/// No answer of this API is larger (a compiled page is at most 1 MiB, a page of rows less than this).
const MAX_BODY: usize = 4 << 20;
const MAX_ATTEMPTS: u32 = 3;
const MAX_WAIT_MS: u64 = 30_000;

/// What came back from a successful request.
#[derive(Debug, Clone)]
pub struct Reply {
    pub status: u16,
    pub etag: Option<String>,
    /// The server sent this answer again for a repeated `Idempotency-Key`.
    pub replayed: bool,
    pub body: Vec<u8>,
}

impl Reply {
    pub fn json<T: serde::de::DeserializeOwned>(&self) -> Result<T, Error> {
        serde_json::from_slice(&self.body).map_err(|e| Error::Bad(e.to_string()))
    }
}

/// One server. Holds no credentials: [`crate::Connection`] adds the bearer.
#[derive(Clone)]
pub struct Http {
    client: reqwest::Client,
    base: Url,
    descriptor: ClientDescriptor,
    backoff_ms: u64,
}

fn loopback(url: &Url) -> bool {
    match url.host() {
        Some(Host::Domain(name)) => name == "localhost",
        Some(Host::Ipv4(ip)) => ip.is_loopback(),
        Some(Host::Ipv6(ip)) => ip.is_loopback(),
        None => false,
    }
}

/// The address a person typed, as a base URL this client will use: HTTPS, or plain HTTP to this machine in a debug build
/// (NXS-SEC-03). No credentials in the address, no query, no fragment.
fn parse_base(text: &str) -> Result<Url, Error> {
    let bad = |why: &str| Error::BadAddress(why.to_string());
    let mut url = Url::parse(text.trim()).map_err(|_| bad("that is not a web address"))?;
    match url.scheme() {
        "https" => {}
        "http" if cfg!(debug_assertions) && loopback(&url) => {}
        "http" => return Err(bad("the address must start with https://")),
        _ => return Err(bad("that is not a web address")),
    }
    if url.host().is_none() || !url.username().is_empty() || url.password().is_some() {
        return Err(bad("the address has no host, or carries a login"));
    }
    url.set_query(None);
    url.set_fragment(None);
    let trimmed = url.path().trim_end_matches('/').to_string();
    url.set_path(&trimmed);
    Ok(url)
}

fn api_error(status: u16, retry_header: Option<u64>, body: &[u8]) -> ApiError {
    if let Ok(ErrorEnvelope { error }) = serde_json::from_slice::<ErrorEnvelope>(body) {
        return ApiError { status, code: error.code, message: error.message, request_id: error.request_id, retry_after: retry_header.or(error.retry_after), reason: error.reason };
    }
    let code = match status {
        401 => ErrorCode::Unauthenticated,
        403 => ErrorCode::Denied,
        404 => ErrorCode::NotFound,
        409 => ErrorCode::Conflict,
        400 | 422 => ErrorCode::Invalid,
        429 => ErrorCode::RateLimited,
        503 => ErrorCode::Maintenance,
        _ => ErrorCode::ServerError,
    };
    ApiError { status, code, message: "the server answered with an error".into(), request_id: String::new(), retry_after: retry_header, reason: None }
}

impl Http {
    pub fn new(address: &str, descriptor: ClientDescriptor) -> Result<Self, Error> {
        let client = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(10))
            .timeout(Duration::from_secs(30))
            .user_agent(format!("MyAether/{}", descriptor.client_version))
            .build()
            .map_err(|e| Error::Network(e.to_string()))?;
        Ok(Self { client, base: parse_base(address)?, descriptor, backoff_ms: 400 })
    }

    /// The base wait between retries (tests make it short).
    pub fn with_backoff(mut self, ms: u64) -> Self {
        self.backoff_ms = ms;
        self
    }

    pub fn base(&self) -> &Url {
        &self.base
    }

    fn url(&self, segments: &[&str], query: &[(&str, String)]) -> Url {
        let mut url = self.base.clone();
        if let Ok(mut path) = url.path_segments_mut() {
            path.pop_if_empty().extend(API_PREFIX.trim_matches('/').split('/')).extend(segments);
        }
        if !query.is_empty() {
            url.query_pairs_mut().extend_pairs(query.iter().map(|(k, v)| (*k, v.as_str())));
        }
        url
    }

    async fn once(&self, method: &Method, url: &Url, bearer: Option<&str>, body: Option<&Value>, headers: &[(&str, &str)]) -> Result<Reply, Error> {
        let mut request = self.client.request(method.clone(), url.clone());
        for (name, value) in self.descriptor.headers() {
            request = request.header(name, value);
        }
        for (name, value) in headers {
            request = request.header(*name, *value);
        }
        if let Some(token) = bearer {
            request = request.bearer_auth(token);
        }
        if let Some(body) = body {
            request = request.header("content-type", "application/json").body(serde_json::to_vec(body).map_err(|e| Error::Bad(e.to_string()))?);
        }
        let mut response = request.send().await.map_err(|e| Error::Network(e.without_url().to_string()))?;
        let status = response.status().as_u16();
        let header = |name: &str| response.headers().get(name).and_then(|v| v.to_str().ok()).map(str::to_string);
        let (etag, retry_after, replayed) = (header("etag"), header("retry-after").and_then(|v| v.parse::<u64>().ok()), header("idempotent-replayed").is_some());
        let mut buffer = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(|e| Error::Network(e.without_url().to_string()))? {
            if buffer.len() + chunk.len() > MAX_BODY {
                return Err(Error::TooLarge);
            }
            buffer.extend_from_slice(&chunk);
        }
        match status {
            200..=299 | 304 => Ok(Reply { status, etag, replayed, body: buffer }),
            _ => Err(Error::Api(api_error(status, retry_after, &buffer))),
        }
    }

    /// Send one request. With `retry`, a connection failure or a 429, 502, 503 or 504 is tried again (capped exponential
    /// backoff with jitter, honoring `Retry-After`); a write must not ask for that unless it carries an idempotency key.
    #[allow(clippy::too_many_arguments)]
    pub async fn send(&self, method: Method, segments: &[&str], query: &[(&str, String)], bearer: Option<&str>, body: Option<&Value>, headers: &[(&str, &str)], retry: bool) -> Result<Reply, Error> {
        let url = self.url(segments, query);
        let mut attempt = 0;
        loop {
            let outcome = self.once(&method, &url, bearer, body, headers).await;
            // Path only: no query, headers or body, so no token or cursor can reach a log.
            let path = segments.join("/");
            match &outcome {
                Ok(r) => log::debug!("{method} /{path} -> {} (attempt {})", r.status, attempt + 1),
                Err(Error::Api(e)) => log::debug!("{method} /{path} -> {} {:?} request_id={} (attempt {})", e.status, e.code, e.request_id, attempt + 1),
                Err(e) => log::debug!("{method} /{path} failed: {e} (attempt {})", attempt + 1),
            }
            let wait = match &outcome {
                Err(Error::Network(_)) => Some(None),
                Err(Error::Api(e)) if matches!(e.status, 429 | 502 | 503 | 504) => Some(e.retry_after),
                _ => None,
            };
            let Some(asked) = wait.filter(|_| retry && attempt + 1 < MAX_ATTEMPTS) else { return outcome };
            let backoff = self.backoff_ms.saturating_mul(1 << attempt);
            let jitter = if backoff > 0 { rand::random::<u64>() % (backoff / 2 + 1) } else { 0 };
            let ms = asked.map_or(backoff + jitter, |s| s.saturating_mul(1000)).min(MAX_WAIT_MS);
            log::warn!("{method} /{path} will be retried in {ms} ms (attempt {} of {MAX_ATTEMPTS})", attempt + 1);
            tokio::time::sleep(Duration::from_millis(ms)).await;
            attempt += 1;
        }
    }
}

/// `GET /discovery`: who the server is, and whether this client and it can talk. No sign-in.
pub async fn discover(http: &Http) -> Result<Discovery, Error> {
    let discovery: Discovery = http.send(Method::GET, &["discovery"], &[], None, None, &[], true).await?.json()?;
    match discovery.negotiate() {
        Negotiation::Use(_) => Ok(discovery),
        Negotiation::ServerTooOld => Err(Error::Bad("the server is too old for this app".into())),
        Negotiation::ClientTooOld => Err(Error::Bad("this app is too old for the server: update it".into())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_https_or_local_http_in_debug_builds_is_accepted() {
        assert_eq!(parse_base("https://aether.example.com/").unwrap().as_str(), "https://aether.example.com/");
        assert_eq!(parse_base(" https://aether.example.com/app/ ").unwrap().path(), "/app");
        assert_eq!(parse_base("https://aether.example.com/?x=1#y").unwrap().as_str(), "https://aether.example.com/");
        for bad in ["http://aether.example.com", "ftp://x", "file:///etc/passwd", "javascript:alert(1)", "https://user:pw@x.example", "https://", "x", ""] {
            assert!(parse_base(bad).is_err(), "{bad:?}");
        }
        assert_eq!(parse_base("http://127.0.0.1:8080").is_ok(), cfg!(debug_assertions), "loopback HTTP only where debug builds allow it");
        assert_eq!(parse_base("http://localhost:8080").is_ok(), cfg!(debug_assertions));
        assert!(parse_base("http://192.168.1.10:8080").is_err(), "a LAN address is not loopback");
    }

    #[test]
    fn urls_encode_what_the_server_chose_and_what_the_person_typed() {
        let descriptor = ClientDescriptor { target: "desktop".into(), client_version: semver::Version::new(0, 1, 0), widgets_hash: "h".into(), protocol: 1 };
        let http = Http::new("https://aether.example.com", descriptor).unwrap();
        assert_eq!(http.url(&["pages", "a b/../c", "data", "rows"], &[("after", "x&y".into())]).as_str(), "https://aether.example.com/api/nexus/v1/pages/a%20b%2F..%2Fc/data/rows?after=x%26y");
    }

    #[test]
    fn an_error_answer_is_read_as_the_protocol_says_or_from_its_status() {
        let body = br#"{"error":{"code":"denied","message":"no","request_id":"r1"}}"#;
        assert_eq!(api_error(403, None, body), ApiError { status: 403, code: ErrorCode::Denied, message: "no".into(), request_id: "r1".into(), retry_after: None, reason: None });
        assert_eq!(api_error(429, Some(7), b"<html>").code, ErrorCode::RateLimited);
        assert_eq!(api_error(429, Some(7), b"<html>").retry_after, Some(7));
        assert_eq!(api_error(502, None, b"").code, ErrorCode::ServerError);
    }
}
