//! The client against the fake server: sign-in, tokens, refreshing, retries, writes and signing out.
use std::sync::Arc;

use nexus_auth::{Pkce, Vault};
use nexus_client::{discover, Connection, DeviceInfo, Error, Http};
use nexus_platform::SecretStore;
use nexus_protocol::{ClientDescriptor, ErrorCode};
use nexus_testkit::{FakeServer, FixedClock, MemorySecrets};
use serde_json::{json, Map, Value};

const REDIRECT: &str = "http://127.0.0.1:47123/cb";

struct World {
    server: FakeServer,
    clock: Arc<FixedClock>,
    store: Arc<MemorySecrets>,
}

fn http(world: &World) -> Http {
    let descriptor = ClientDescriptor { target: "desktop".into(), client_version: semver::Version::new(0, 1, 0), widgets_hash: "h".into(), protocol: 1 };
    Http::new(&world.server.url, descriptor).unwrap().with_backoff(1)
}

fn vault(world: &World, server_id: &str) -> Vault {
    Vault::new(world.store.clone(), server_id, "p1").unwrap()
}

async fn world() -> World {
    let clock = Arc::new(FixedClock::new(1_800_000_000));
    World { server: FakeServer::start(clock.clone()).await, clock, store: Arc::new(MemorySecrets::default()) }
}

async fn sign_in(world: &World) -> Connection {
    let pkce = Pkce::new();
    let code = world.server.issue_code(&pkce.challenge, REDIRECT);
    let info = DeviceInfo { name: "test".into(), platform: "linux".into(), app_version: "0.1.0".into() };
    Connection::sign_in(http(world), "srv_fake", vault(world, "srv_fake"), world.clock.clone(), &code, &pkce.verifier, REDIRECT, &info).await.unwrap()
}

fn input(title: &str) -> Map<String, Value> {
    json!({ "title": title }).as_object().unwrap().clone()
}

#[tokio::test]
async fn signing_in_keeps_the_credentials_in_the_secret_store_and_the_account_works() {
    let w = world().await;
    let info = discover(&http(&w)).await.unwrap();
    assert_eq!(info.server_id, "srv_fake");
    let connection = sign_in(&w).await;
    assert_eq!(w.store.keys(), ["nexus/srv_fake/p1/device_id", "nexus/srv_fake/p1/device_key", "nexus/srv_fake/p1/refresh"], "and nothing else: no access token");
    assert!(connection.catalog(None).await.unwrap().unwrap().groups.is_empty());
    assert!(connection.catalog(Some("\"cat-1\"")).await.unwrap().is_none(), "a current ETag is a 304");
    assert_eq!(w.server.hits("POST /auth/token"), 1, "the sign-in is the only token call so far");
}

#[tokio::test]
async fn a_code_for_another_challenge_or_a_server_with_another_id_gets_nothing() {
    let w = world().await;
    let (pkce, other) = (Pkce::new(), Pkce::new());
    let code = w.server.issue_code(&other.challenge, REDIRECT);
    let info = DeviceInfo { name: "t".into(), platform: "linux".into(), app_version: "0.1.0".into() };
    let wrong = Connection::sign_in(http(&w), "srv_fake", vault(&w, "srv_fake"), w.clock.clone(), &code, &pkce.verifier, REDIRECT, &info).await;
    assert!(matches!(wrong, Err(Error::Api(ref e)) if e.status == 400), "the verifier is not the one the code was made for");
    // The server's id is not the one the person confirmed (NXS-SEC-02): refused, and nothing stored.
    let code = w.server.issue_code(&pkce.challenge, REDIRECT);
    let changed = Connection::sign_in(http(&w), "srv_other", vault(&w, "srv_other"), w.clock.clone(), &code, &pkce.verifier, REDIRECT, &info).await;
    assert!(matches!(changed, Err(Error::ServerChanged { ref expected, ref got }) if expected == "srv_other" && got == "srv_fake"));
    assert!(w.store.keys().is_empty());
}

#[tokio::test]
async fn an_access_token_that_ran_out_is_replaced_and_the_refresh_token_rotates() {
    let w = world().await;
    let connection = sign_in(&w).await;
    let before = w.store.get("nexus/srv_fake/p1/refresh").unwrap().unwrap();
    w.clock.advance(601);
    connection.catalog(None).await.unwrap();
    assert_eq!(w.server.hits("POST /auth/token"), 2);
    assert_ne!(w.store.get("nexus/srv_fake/p1/refresh").unwrap().unwrap(), before, "a new refresh token was kept");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn calls_at_the_same_moment_share_one_refresh() {
    let w = world().await;
    let connection = Arc::new(sign_in(&w).await);
    w.clock.advance(601);
    let calls: Vec<_> = (0..8).map(|_| tokio::spawn({ let c = connection.clone(); async move { c.catalog(None).await.map(|_| ()) } })).collect();
    for call in calls {
        call.await.unwrap().unwrap();
    }
    assert_eq!(w.server.hits("POST /auth/token"), 2, "one refresh, not eight (two uses of one refresh token look like theft)");
}

#[tokio::test]
async fn a_token_the_server_no_longer_knows_is_replaced_and_the_call_goes_through() {
    let w = world().await;
    let connection = sign_in(&w).await;
    w.server.expire_access_tokens();
    assert!(connection.catalog(None).await.unwrap().is_some());
    assert_eq!(w.server.hits("POST /auth/token"), 2);
    assert_eq!(w.server.hits("GET /catalog"), 2, "refused once, then answered");
}

#[tokio::test]
async fn a_removed_device_is_signed_out_and_its_dead_refresh_token_forgotten() {
    let w = world().await;
    let connection = sign_in(&w).await;
    let id = connection.device_id().unwrap().unwrap();
    connection.remove_device(&id).await.unwrap();
    assert!(matches!(connection.catalog(None).await, Err(Error::SignedOut)));
    assert!(w.store.get("nexus/srv_fake/p1/refresh").unwrap().is_none());
    assert!(w.store.get("nexus/srv_fake/p1/device_key").unwrap().is_some(), "the key stays for the next sign-in");
    assert!(matches!(connection.catalog(None).await, Err(Error::SignedOut)), "and it stays signed out");
}

#[tokio::test]
async fn a_copied_refresh_token_is_no_use_without_the_devices_key() {
    let w = world().await;
    let _victim = sign_in(&w).await;
    // A thief has the refresh token (copied from the secret store) but not the key.
    let thief_store = Arc::new(MemorySecrets::default());
    let vault = Vault::new(thief_store, "srv_fake", "p1").unwrap();
    vault.save_refresh_token(&String::from_utf8(w.store.get("nexus/srv_fake/p1/refresh").unwrap().unwrap()).unwrap()).unwrap();
    vault.save_device_key(&nexus_auth::DeviceKey::generate()).unwrap();
    let thief = Connection::resume(http(&w), "srv_fake", vault, w.clock.clone()).unwrap().unwrap();
    assert!(matches!(thief.catalog(None).await, Err(Error::SignedOut)));
}

#[tokio::test]
async fn a_new_run_resumes_from_the_secret_store_and_an_empty_store_has_nothing_to_resume() {
    let w = world().await;
    assert!(Connection::resume(http(&w), "srv_fake", vault(&w, "srv_fake"), w.clock.clone()).unwrap().is_none());
    drop(sign_in(&w).await);
    let again = Connection::resume(http(&w), "srv_fake", vault(&w, "srv_fake"), w.clock.clone()).unwrap().unwrap();
    assert!(again.catalog(None).await.unwrap().is_some(), "the first call refreshes");
    assert!(Connection::resume(http(&w), "srv_other", vault(&w, "srv_other"), w.clock.clone()).unwrap().is_none(), "credentials are per server");
}

#[tokio::test]
async fn reads_are_retried_and_writes_only_with_a_key() {
    let w = world().await;
    let connection = sign_in(&w).await;
    w.server.with(|s| s.fail.extend([(429, Some(0)), (503, None)]));
    assert!(connection.catalog(None).await.is_ok(), "429 then 503 then the answer");
    assert_eq!(w.server.hits("GET /catalog"), 3);
    w.server.with(|s| s.fail.extend([(503, None), (503, None), (503, None)]));
    assert!(matches!(connection.catalog(None).await, Err(Error::Api(e)) if e.status == 503), "three tries, then the error");

    w.server.with(|s| s.fail.push_back((503, None)));
    assert!(matches!(connection.act("p", "a", None, input("x"), None).await, Err(Error::Api(e)) if e.status == 503));
    assert_eq!(w.server.hits("POST /pages/{id}/actions/{action}"), 1, "a write without a key is not tried again");
    w.server.with(|s| s.fail.push_back((503, None)));
    assert_eq!(connection.act("p", "a", None, input("x"), Some("k1")).await.unwrap().status, 201);
    assert_eq!(w.server.with(|s| s.writes.len()), 1);
}

#[tokio::test]
async fn a_repeated_write_with_the_same_key_is_answered_once() {
    let w = world().await;
    let connection = sign_in(&w).await;
    let first = connection.act("p", "a", None, input("x"), Some("k")).await.unwrap();
    let second = connection.act("p", "a", None, input("x"), Some("k")).await.unwrap();
    assert!(!first.replayed && second.replayed);
    assert_eq!(first.body, second.body);
    assert_eq!(w.server.with(|s| s.writes.len()), 1);
    match connection.act("p", "a", None, input("invalid"), None).await {
        Err(Error::Api(e)) => assert_eq!((e.status, e.code, e.request_id.as_str()), (422, ErrorCode::Invalid, "req_fake")),
        other => panic!("{other:?}"),
    }
}

#[tokio::test]
async fn pages_and_rows_come_with_etags_and_cursors() {
    let w = world().await;
    let connection = sign_in(&w).await;
    w.server.with(|s| {
        s.pages.insert("a.list".into(), json!({ "id": "a.list", "revision": "r1" }));
        s.rows.insert(("a.list".into(), "rows".into()), (1..=5).map(|n| json!({ "id": format!("r:{n}") })).collect());
    });
    let (bytes, etag) = connection.page("a.list", None).await.unwrap().unwrap();
    assert_eq!(serde_json::from_slice::<Value>(&bytes).unwrap()["id"], "a.list");
    assert!(connection.page("a.list", etag.as_deref()).await.unwrap().is_none());
    assert!(matches!(connection.page("nope", None).await, Err(Error::Api(e)) if e.code == ErrorCode::NotFound));
    let (mut seen, mut after) = (Vec::new(), None::<String>);
    loop {
        let page = connection.rows("a.list", "rows", after.as_deref(), Some(2)).await.unwrap();
        seen.extend(page.data.iter().map(|r| r["id"].as_str().unwrap().to_string()));
        match page.next {
            Some(next) => after = Some(next),
            None => break,
        }
    }
    assert_eq!(seen, ["r:1", "r:2", "r:3", "r:4", "r:5"]);
}

#[tokio::test]
async fn signing_out_deletes_everything_here_even_if_the_server_cannot_be_reached() {
    let w = world().await;
    sign_in(&w).await.sign_out().await.unwrap();
    assert!(w.store.keys().is_empty());
    assert_eq!(w.server.hits("POST /auth/revoke"), 1, "the server was told");

    let connection = sign_in(&w).await;
    let World { server, store, .. } = w;
    drop(server);
    connection.sign_out().await.unwrap();
    assert!(store.keys().is_empty(), "NXS-SEC-32: local deletion does not wait for the server");
}

#[tokio::test]
async fn a_redirect_is_not_followed() {
    let w = world().await;
    let answer = http(&w).send(reqwest::Method::GET, &["redirect"], &[], None, None, &[], false).await;
    assert!(matches!(answer, Err(Error::Api(e)) if e.status == 302), "NXS-SEC-03");
}
