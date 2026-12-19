use std::sync::Arc;

use nexus_client::DeviceInfo;
use nexus_engine::{Engine, EngineError, Joining, State};
use nexus_page_schema::ClientCaps;
use nexus_protocol::ClientDescriptor;
use nexus_testkit::{FakeServer, FixedClock, MemorySecrets};
use serde_json::{json, Value};

const REDIRECT: &str = "http://127.0.0.1:47123/cb";

fn page_json(id: &str) -> Value {
    let mut page: Value = serde_json::from_str(
        &std::fs::read_to_string(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../fixtures/pages/valid/lead_edit.json"
        ))
        .unwrap(),
    )
    .unwrap();
    page["id"] = json!(id);
    page
}

struct World {
    server: FakeServer,
    store: Arc<MemorySecrets>,
    clock: Arc<FixedClock>,
}

async fn world() -> World {
    let clock = Arc::new(FixedClock::new(1_800_000_000));
    World {
        server: FakeServer::start(clock.clone()).await,
        store: Arc::new(MemorySecrets::default()),
        clock,
    }
}

fn engine(w: &World) -> Engine {
    engine_of(w, "p1")
}

fn engine_of(w: &World, profile: &str) -> Engine {
    let descriptor = ClientDescriptor {
        target: "desktop".into(),
        client_version: semver::Version::new(0, 1, 0),
        widgets_hash: "h".into(),
        protocol: 1,
    };
    let info = DeviceInfo {
        name: "t".into(),
        platform: "linux".into(),
        app_version: "0.1.0".into(),
    };
    Engine::new(
        descriptor,
        ClientCaps::full([]),
        info,
        w.store.clone(),
        profile,
        w.clock.clone(),
    )
}

/// What the browser does: take the challenge from the sign-in address, get a code, come back.
async fn sign_in(w: &World, e: &mut Engine) {
    e.add_server(&w.server.url).await.unwrap();
    let url = e.begin_sign_in(REDIRECT).unwrap().url;
    let q: std::collections::HashMap<_, _> = url.query_pairs().into_owned().collect();
    let code = w
        .server
        .issue_code(&q["code_challenge"], &q["redirect_uri"]);
    e.complete_sign_in(&format!("{REDIRECT}?code={code}&state={}", q["state"]))
        .await
        .unwrap();
}

#[tokio::test]
async fn the_states_follow_the_sign_in_and_nothing_works_before_it() {
    let w = world().await;
    let mut e = engine(&w);
    assert_eq!(e.state(), &State::NoServer);
    assert!(matches!(e.catalog().await, Err(EngineError::State(_))));
    assert!(e.begin_sign_in(REDIRECT).is_err());
    assert_eq!(e.add_server(&w.server.url).await.unwrap(), "srv_fake");
    assert!(matches!(e.state(), State::Discovered { .. }));
    assert!(matches!(e.catalog().await, Err(EngineError::State(_))));
    let q: std::collections::HashMap<_, _> = e
        .begin_sign_in(REDIRECT)
        .unwrap()
        .url
        .query_pairs()
        .into_owned()
        .collect();
    // A callback with the wrong state does not complete it, and the sign-in stays open.
    assert!(e
        .complete_sign_in(&format!("{REDIRECT}?code=x&state=bad"))
        .await
        .is_err());
    assert!(matches!(e.state(), State::Discovered { .. }));
    let code = w.server.issue_code(&q["code_challenge"], REDIRECT);
    e.complete_sign_in(&format!("{REDIRECT}?code={code}&state={}", q["state"]))
        .await
        .unwrap();
    assert!(matches!(e.state(), State::Active { .. }));
    assert!(e.catalog().await.unwrap().is_some());
    assert!(
        e.catalog().await.unwrap().is_none(),
        "unchanged since the last call"
    );
}

#[tokio::test]
async fn a_page_opens_valid_and_only_as_the_page_asked_for() {
    let w = world().await;
    let mut e = engine(&w);
    sign_in(&w, &mut e).await;
    w.server.with(|s| {
        s.pages
            .insert("tokplug.edit".into(), page_json("tokplug.edit"));
        s.pages
            .insert("tokplug.swapped".into(), page_json("tokplug.other"));
        let mut bad = page_json("tokplug.bad");
        bad["requires_widgets"] = json!(["text"]);
        s.pages.insert("tokplug.bad".into(), bad);
    });
    assert_eq!(
        e.open_page("tokplug.edit").await.unwrap().page.id,
        "tokplug.edit"
    );
    assert!(
        e.open_page("tokplug.edit").await.is_ok(),
        "the second open is a 304"
    );
    assert!(
        matches!(
            e.open_page("tokplug.swapped").await,
            Err(EngineError::BadPage(_))
        ),
        "the server sent another page"
    );
    assert!(
        matches!(
            e.open_page("tokplug.bad").await,
            Err(EngineError::BadPage(_))
        ),
        "the declared widgets do not match the page"
    );
    assert!(matches!(
        e.open_page("nope").await,
        Err(EngineError::Client(_))
    ));
}

#[tokio::test]
async fn data_and_writes_go_only_where_the_page_says() {
    let w = world().await;
    let mut e = engine(&w);
    sign_in(&w, &mut e).await;
    let page = page_json("tokplug.edit");
    let (source, action) = (
        page["data"][0]["id"].as_str().unwrap().to_string(),
        page["actions"]
            .as_array()
            .unwrap()
            .iter()
            .find(|a| a["kind"] == "invoke")
            .unwrap()
            .clone(),
    );
    w.server.with(|s| {
        s.rows.insert(
            ("tokplug.edit".into(), source.clone()),
            vec![json!({ "id": "r:1" })],
        );
        s.pages.insert("tokplug.edit".into(), page);
    });
    assert!(
        matches!(
            e.rows("tokplug.edit", &source, None).await,
            Err(EngineError::State(_))
        ),
        "open it first"
    );
    e.open_page("tokplug.edit").await.unwrap();
    assert_eq!(
        e.rows("tokplug.edit", &source, None)
            .await
            .unwrap()
            .data
            .len(),
        1
    );
    assert!(matches!(
        e.rows("tokplug.edit", "elsewhere", None).await,
        Err(EngineError::Undeclared(_))
    ));
    assert!(matches!(
        e.invoke("tokplug.edit", "not_an_action", None, Default::default())
            .await,
        Err(EngineError::Undeclared(_))
    ));
    let id = action["id"].as_str().unwrap();
    let op = action["operation"].as_str().unwrap();
    if op != "create" {
        assert!(matches!(
            e.invoke("tokplug.edit", id, None, Default::default()).await,
            Err(EngineError::MissingId)
        ));
    }
    let (status, body) = e
        .invoke(
            "tokplug.edit",
            id,
            Some("r:1"),
            json!({ "title": "x" }).as_object().unwrap().clone(),
        )
        .await
        .unwrap();
    assert_eq!(status, 201);
    assert_eq!(body["data"]["title"], "x");
    assert_eq!(w.server.with(|s| s.writes.len()), 1);
}

#[tokio::test]
async fn a_dead_account_locks_the_app_and_signing_out_leaves_nothing() {
    let w = world().await;
    let mut e = engine(&w);
    sign_in(&w, &mut e).await;
    // The server forgets this device: the next refresh is refused.
    w.server.with(|s| s.revoke_all());
    w.server.expire_access_tokens();
    assert!(e.catalog().await.is_err());
    assert!(matches!(e.state(), State::Locked { .. }));
    // Sign in again from Locked, then out.
    let q: std::collections::HashMap<_, _> = e
        .begin_sign_in(REDIRECT)
        .unwrap()
        .url
        .query_pairs()
        .into_owned()
        .collect();
    let code = w.server.issue_code(&q["code_challenge"], REDIRECT);
    e.complete_sign_in(&format!("{REDIRECT}?code={code}&state={}", q["state"]))
        .await
        .unwrap();
    assert!(matches!(e.state(), State::Active { .. }));
    e.sign_out().await.unwrap();
    assert!(matches!(e.state(), State::Discovered { .. }));
    assert!(w.store.keys().is_empty());
}

#[tokio::test]
async fn resuming_needs_the_same_server_and_finds_the_account() {
    let w = world().await;
    sign_in(&w, &mut engine(&w)).await;
    let mut again = engine(&w);
    assert!(again.resume(&w.server.url, "srv_fake").await.unwrap());
    assert!(again.catalog().await.unwrap().is_some());
    let mut other = engine(&w);
    assert!(
        other.resume(&w.server.url, "srv_other").await.is_err(),
        "NXS-SEC-02"
    );
    w.server.with(|s| s.server_id = "srv_changed".into());
    assert!(engine(&w).resume(&w.server.url, "srv_fake").await.is_err());
}

#[tokio::test]
async fn a_device_code_signs_in_once_the_person_approves_and_not_after_a_refusal() {
    use nexus_engine::DeviceStatus;
    let w = world().await;
    let mut e = engine(&w);
    e.add_server(&w.server.url).await.unwrap();
    let shown = e.begin_device_sign_in().await.unwrap();
    assert_eq!(shown.url.path(), "/web/nexus/device");
    assert_eq!(shown.url.query(), Some(&*format!("user_code={}", shown.user_code)));
    assert_eq!(e.poll_device_sign_in().await.unwrap(), DeviceStatus::Pending);
    assert!(matches!(e.state(), State::Discovered { .. }), "nothing is kept before the person decides");
    assert!(w.server.decide_device(&shown.user_code, true));
    assert_eq!(e.poll_device_sign_in().await.unwrap(), DeviceStatus::Done);
    assert!(matches!(e.state(), State::Active { .. }));
    assert!(e.catalog().await.is_ok(), "the account works");
    assert!(
        e.poll_device_sign_in().await.is_err(),
        "an approved code signs in once"
    );

    let mut other = engine(&w);
    other.add_server(&w.server.url).await.unwrap();
    let shown = other.begin_device_sign_in().await.unwrap();
    assert!(w.server.decide_device(&shown.user_code, false));
    let refused = other.poll_device_sign_in().await.unwrap_err();
    assert!(refused.to_string().contains("denied"), "{refused}");
    assert!(
        matches!(other.state(), State::Discovered { .. }),
        "a refusal signs nobody in"
    );
    assert!(
        other.poll_device_sign_in().await.is_err(),
        "and the refused code is gone"
    );
}

#[tokio::test]
async fn an_offline_page_serves_its_last_rows_when_the_server_is_gone_and_others_do_not() {
    let w = world().await;
    let mut e = engine(&w);
    sign_in(&w, &mut e).await;
    let (mut on, off) = (page_json("tokplug.on"), page_json("tokplug.off"));
    on["offline"] = json!({ "policy": "read" });
    let source = on["data"][0]["id"].as_str().unwrap().to_string();
    w.server.with(|s| {
        for (id, page) in [("tokplug.on", on), ("tokplug.off", off)] {
            s.rows.insert((id.into(), source.clone()), vec![json!({ "id": "r:1" })]);
            s.pages.insert(id.into(), page);
        }
    });
    e.open_page("tokplug.on").await.unwrap();
    e.open_page("tokplug.off").await.unwrap();
    let (fresh, age) = e.rows_or_stale("tokplug.on", &source).await.unwrap();
    assert_eq!((fresh.data.len(), age), (1, None));
    e.rows_or_stale("tokplug.off", &source).await.unwrap();

    let World { server, .. } = w;
    drop(server); // the network is gone
    let (stale, age) = e.rows_or_stale("tokplug.on", &source).await.unwrap();
    assert_eq!((stale.data.len(), age), (1, Some(1_800_000_000)));
    assert!(matches!(
        e.rows_or_stale("tokplug.off", &source).await,
        Err(EngineError::Client(nexus_client::Error::Network(_)))
    ));
}

#[tokio::test]
async fn two_accounts_on_one_server_keep_their_own_sign_ins() {
    let w = world().await;
    sign_in(&w, &mut engine_of(&w, "p1")).await;
    sign_in(&w, &mut engine_of(&w, "p2")).await;
    assert_eq!(w.store.keys().len(), 6, "neither replaced the other");
    let (mut one, mut two) = (engine_of(&w, "p1"), engine_of(&w, "p2"));
    assert!(one.resume(&w.server.url, "srv_fake").await.unwrap());
    assert!(two.resume(&w.server.url, "srv_fake").await.unwrap());
    one.sign_out().await.unwrap();
    assert!(two.catalog().await.unwrap().is_some(), "signing out of one leaves the other");
    assert!(!engine_of(&w, "p1").resume(&w.server.url, "srv_fake").await.unwrap());
}

#[tokio::test]
async fn connecting_again_fetches_the_catalog_again() {
    let w = world().await;
    let mut e = engine(&w);
    sign_in(&w, &mut e).await;
    assert!(e.catalog().await.unwrap().is_some());
    assert!(e.resume(&w.server.url, "srv_fake").await.unwrap());
    assert!(e.catalog().await.unwrap().is_some(), "not \"unchanged\": the screen was cleared");
}

#[tokio::test]
async fn someone_in_no_organization_can_only_start() {
    let w = world().await;
    w.server.with(|s| {
        s.in_organization = false;
        s.sign_up = Some(json!({ "mode": "open", "choices": ["join", "business"], "confirm_email": true }));
    });
    let mut e = engine(&w);
    assert!(e.start().await.is_err(), "not before signing in");
    sign_in(&w, &mut e).await;
    assert_eq!(e.sign_up().unwrap().choices, ["join", "business"]);
    assert!(e.catalog().await.unwrap_err().no_organization());
    assert!(matches!(e.state(), State::Active { .. }), "still signed in");

    let start = e.start().await.unwrap();
    assert!(!start.has_organization);
    assert_eq!(start.invitations[0].organization.as_deref(), Some("Acme"));
    let refused = e.join(Joining::Code("BAD".into())).await.unwrap_err();
    assert!(refused.to_string().contains("does not work") && !refused.no_organization());
    let entered = e.join(Joining::Listed(start.invitations[0].id.clone())).await.unwrap();
    assert_eq!((entered.organization.name.as_str(), entered.next), ("Acme", nexus_protocol::EnteredNext::Open));
    assert!(e.catalog().await.unwrap().is_some(), "the same sign-in opens it");
}

#[tokio::test]
async fn an_organization_starts_with_what_the_person_answered() {
    let w = world().await;
    w.server.with(|s| s.next = "add_profile".into());
    let mut e = engine(&w);
    sign_in(&w, &mut e).await;
    assert!(e.sign_up().is_none(), "this server says nothing about signing up");
    let way = e.start().await.unwrap().ways.remove(0);
    let flow = e.steps(&way.id).await.unwrap();
    assert_eq!((way.to.as_str(), flow.steps[0].fields[0].kind.as_str()), ("organization", "text"));
    let answers = json!({ "name": "Kora" });
    let entered = e.start_way(&way.id, answers.as_object().unwrap()).await.unwrap();
    assert_eq!((entered.organization.name.as_str(), entered.next), ("Kora", nexus_protocol::EnteredNext::AddProfile));
    assert_eq!(w.server.with(|s| s.writes.clone()), [json!({ "answers": { "name": "Kora" } })]);
}
