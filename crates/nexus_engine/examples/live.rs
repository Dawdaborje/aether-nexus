//! Drives the engine against a real server. Not a test: `scripts/live_check.py` runs it and plays the browser.
//! Protocol on stdout/stdin: prints `SIGNIN <url>`, waits for a line with the callback address, then prints `OK`/`FAIL` lines.
use std::io::BufRead;
use std::sync::{Arc, Mutex};

use nexus_client::DeviceInfo;
use nexus_engine::{Engine, State};
use nexus_page_schema::ClientCaps;
use nexus_platform::{PlatformError, SecretStore, SystemClock};
use nexus_protocol::ClientDescriptor;
use serde_json::json;

#[derive(Default)]
struct Secrets(Mutex<std::collections::HashMap<String, Vec<u8>>>);
impl SecretStore for Secrets {
    fn get(&self, k: &str) -> Result<Option<Vec<u8>>, PlatformError> {
        Ok(self.0.lock().unwrap().get(k).cloned())
    }
    fn set(&self, k: &str, v: &[u8]) -> Result<(), PlatformError> {
        self.0.lock().unwrap().insert(k.into(), v.to_vec());
        Ok(())
    }
    fn delete(&self, k: &str) -> Result<(), PlatformError> {
        self.0.lock().unwrap().remove(k);
        Ok(())
    }
}

fn report(name: &str, ok: bool, detail: impl std::fmt::Debug) {
    println!(
        "{} {name}{}",
        if ok { "OK  " } else { "FAIL" },
        if ok {
            String::new()
        } else {
            format!("  -> {detail:?}")
        }
    );
}

#[tokio::main]
async fn main() {
    let (address, owner) = (
        std::env::args()
            .nth(1)
            .expect("usage: live <server address> <record id of the signed-in person>"),
        std::env::args().nth(2).unwrap(),
    );
    let descriptor = ClientDescriptor {
        target: "desktop".into(),
        client_version: semver::Version::new(0, 1, 0),
        widgets_hash: "live".into(),
        protocol: 1,
    };
    let info = DeviceInfo {
        name: "live check".into(),
        platform: "linux".into(),
        app_version: "0.1.0".into(),
    };
    let store = Arc::new(Secrets::default());
    let mut e = Engine::new(
        descriptor,
        ClientCaps::full([]),
        info,
        store.clone(),
        "live",
        Arc::new(SystemClock),
    );

    let server_id = e.add_server(&address).await;
    report("discovery", server_id.is_ok(), &server_id);
    println!(
        "SIGNIN {}",
        e.begin_sign_in("http://127.0.0.1:47123/cb").unwrap().url
    );
    let mut callback = String::new();
    std::io::stdin().lock().read_line(&mut callback).unwrap();
    let signed = e.complete_sign_in(callback.trim()).await;
    report(
        "sign-in with the code the web gave",
        signed.is_ok() && matches!(e.state(), State::Active { .. }),
        &signed,
    );

    let catalog = e.catalog().await.ok().flatten();
    let ids: Vec<String> = catalog
        .iter()
        .flat_map(|c| c.pages.iter().map(|p| p.id.clone()))
        .collect();
    report(
        "catalog lists the staff pages",
        ids.contains(&"tokplug.lead_list".into()) && ids.contains(&"tokplug.lead_new".into()),
        &ids,
    );
    report(
        "catalog is unchanged the second time",
        matches!(e.catalog().await, Ok(None)),
        (),
    );

    for id in ["tokplug.lead_list", "tokplug.lead_new", "tokplug.lead_edit"] {
        let opened = e.open_page(id).await;
        report(
            &format!("open {id} (validated by check())"),
            opened.is_ok(),
            opened.as_ref().err(),
        );
    }
    let list = e.open_page("tokplug.lead_list").await.unwrap().page;
    let source = list.data[0].id().to_string();
    let rows = e.rows("tokplug.lead_list", &source, None).await;
    report("rows of the list page", rows.is_ok(), rows.as_ref().err());

    let created = e
        .invoke(
            "tokplug.lead_new",
            "submit",
            None,
            json!({ "title": "from the engine", "owner": owner })
                .as_object()
                .unwrap()
                .clone(),
        )
        .await;
    report(
        "create a record with an action",
        matches!(created, Ok((201, _))),
        &created,
    );
    let seen = e.rows("tokplug.lead_list", &source, None).await.map(|r| {
        r.data
            .iter()
            .any(|row| row.to_string().contains("from the engine"))
    });
    report(
        "the new record is in the list",
        matches!(seen, Ok(true)),
        &seen,
    );

    report(
        "an undeclared action is refused before the network",
        e.invoke("tokplug.lead_new", "nope", None, Default::default())
            .await
            .is_err(),
        (),
    );
    e.sign_out().await.unwrap();
    report(
        "sign-out leaves the engine without credentials",
        matches!(e.state(), State::Discovered { .. }) && store.0.lock().unwrap().is_empty(),
        (),
    );
    println!("DONE");
}
