//! Slint screens plus the glue between them and `nexus_engine` (architecture.md section 4.1). Both apps call `run`.
//!
//! shortcut: the one sign-in flow is the device code (no deep link needed on Android), and the one widget drawn is a
//! list page (`List` plus its columns). `caps()` advertises only that, so the engine's compat check turns every other
//! page into "update the app" instead of drawing it wrong. Widen both together as widgets are added.

slint::include_modules!();

mod config;
mod logging;

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use nexus_client::DeviceInfo;
use nexus_engine::{DeviceStatus, Engine, EngineError, State};
use nexus_page_schema::{ClientCaps, Node, Page, Widget};
use nexus_platform::{Clock, SecretStore, SystemClock};
use nexus_protocol::ClientDescriptor;
use serde_json::Value;
use slint::{ModelRc, SharedString, VecModel, Weak};
use tokio::sync::Mutex;

pub fn caps() -> ClientCaps {
    ClientCaps {
        widgets: [Widget::List].into_iter().collect(),
        devices: Default::default(),
    }
}

/// What the app keeps next to its settings: which server it signed in to (engine.rs: the caller holds these).
#[derive(serde::Serialize, serde::Deserialize)]
struct Saved {
    address: String,
    server_id: String,
}

fn saved_path(dir: &std::path::Path) -> PathBuf {
    dir.join("server.json")
}

/// The text a row shows for a field: strings as they are, other scalars printed, anything else empty.
fn cell(row: &Value, field: &str) -> String {
    match row.get(field) {
        Some(Value::String(s)) => s.clone(),
        Some(v @ (Value::Number(_) | Value::Bool(_))) => v.to_string(),
        _ => String::new(),
    }
}

/// The page's list: its data source id and the two fields a row shows (first two columns by priority).
fn list_of(page: &Page) -> Option<(&str, Vec<&str>)> {
    fn find(n: &Node) -> Option<&Node> {
        if n.widget == Widget::List {
            return Some(n);
        }
        n.children.iter().find_map(find)
    }
    let node = find(&page.root)?;
    let mut cols: Vec<_> = node.columns.iter().collect();
    cols.sort_by_key(|c| c.priority); // stable: field order breaks ties
    Some((node.data.as_deref()?, cols.iter().take(2).map(|c| c.field.as_str()).collect()))
}

fn to_items(rows: &[Value], fields: &[&str]) -> Vec<Item> {
    rows.iter()
        .map(|r| Item {
            title: cell(r, fields.first().copied().unwrap_or("")).into(),
            subtitle: cell(r, fields.get(1).copied().unwrap_or("")).into(),
        })
        .collect()
}

fn message(e: &EngineError) -> String {
    e.to_string()
}

type Shared = Arc<Mutex<Engine>>;

/// Run an async step on the runtime and hand its result to the UI thread.
fn spawn_ui<F, Fut>(rt: &tokio::runtime::Handle, win: &Weak<MainWindow>, f: F)
where
    F: FnOnce(Weak<MainWindow>) -> Fut + Send + 'static,
    Fut: std::future::Future<Output = ()> + Send + 'static,
{
    rt.spawn(f(win.clone()));
}

fn set(win: &Weak<MainWindow>, f: impl FnOnce(&MainWindow) + Send + 'static) {
    let _ = win.upgrade_in_event_loop(move |w| f(&w));
}

async fn show_catalog(engine: &Shared, win: &Weak<MainWindow>) {
    let result = engine.lock().await.catalog().await;
    match result {
        Ok(catalog) => {
            let entries: Vec<Entry> = catalog
                .map(|c| {
                    c.groups
                        .iter()
                        .flat_map(|g| {
                            g.pages.iter().filter_map(|id| {
                                let p = c.pages.iter().find(|p| &p.id == id)?;
                                Some(Entry {
                                    id: p.id.clone().into(),
                                    label: p.title.default.clone().into(),
                                    group: g.label.clone().into(),
                                })
                            })
                        })
                        .collect()
                })
                .unwrap_or_default();
            set(win, move |w| {
                w.set_entries(ModelRc::new(VecModel::from(entries)));
                w.set_status("".into());
                w.set_screen("catalog".into());
            });
        }
        Err(e) => fail(engine, win, e).await,
    }
}

/// An error back to the person; a locked app goes back to sign-in.
async fn fail(engine: &Shared, win: &Weak<MainWindow>, e: EngineError) {
    let locked = matches!(engine.lock().await.state(), State::Locked { .. });
    let text = message(&e);
    log::warn!("shown to the person: {text}");
    set(win, move |w| {
        w.set_busy(false);
        w.set_status(text.into());
        if locked {
            w.set_screen("connect".into());
        }
    });
}

async fn sign_in_flow(engine: Shared, win: Weak<MainWindow>, dir: PathBuf, address: String) {
    let begun = engine.lock().await.begin_device_sign_in().await;
    let shown = match begun {
        Ok(s) => s,
        Err(e) => return fail(&engine, &win, e).await,
    };
    let (code, url) = (shown.user_code.clone(), shown.url.to_string());
    set(&win, move |w| {
        w.set_user_code(code.into());
        w.set_verify_url(url.into());
        w.set_status("".into());
        w.set_screen("code".into());
    });
    let mut wait = shown.interval.max(1);
    let mut left = shown.expires_in;
    while left > 0 {
        tokio::time::sleep(Duration::from_secs(wait)).await;
        left = left.saturating_sub(wait);
        let polled = engine.lock().await.poll_device_sign_in().await;
        match polled {
            Ok(DeviceStatus::Pending) => {}
            Ok(DeviceStatus::SlowDown) => wait += 5,
            Ok(DeviceStatus::Done) => {
                let server_id = match engine.lock().await.state() {
                    State::Active { server_id } => server_id.clone(),
                    _ => String::new(),
                };
                let saved = serde_json::to_vec(&Saved { address, server_id }).unwrap_or_default();
                if let Err(e) = std::fs::write(saved_path(&dir), saved) {
                    let text = format!("could not remember the server: {e}");
                    set(&win, move |w| w.set_status(text.into()));
                }
                return show_catalog(&engine, &win).await;
            }
            Err(e) => return fail(&engine, &win, e).await,
        }
    }
    set(&win, |w| {
        w.set_status("The code ran out. Connect again.".into());
        w.set_screen("connect".into());
    });
}

/// Reach a server and start signing in. A pinned server id (from the config file) must match what the server says.
async fn connect_flow(engine: Shared, win: Weak<MainWindow>, dir: PathBuf, address: String, pin: Option<String>) {
    let added = engine.lock().await.add_server(&address).await;
    set(&win, |w| w.set_busy(false));
    match added {
        Ok(found) if pin.as_ref().is_some_and(|p| *p != found) => {
            log::error!("server id {found} is not the configured one: not signing in");
            set(&win, |w| w.set_status("This server is not the one the config file names.".into()));
        }
        Ok(_) => sign_in_flow(engine, win, dir, address).await,
        Err(e) => fail(&engine, &win, e).await,
    }
}

/// Build the window, wire it to a fresh engine and run until it closes. `data_dir` holds the saved sign-in; `config_path`
/// is the optional `config.toml` (see `config`) that points the app at a server without typing.
pub fn run(
    target: &str,
    store: Arc<dyn SecretStore>,
    data_dir: PathBuf,
    config_path: PathBuf,
) -> Result<(), slint::PlatformError> {
    let (config, config_error) = match config::load(&config_path) {
        Ok(c) => (c.unwrap_or_default(), None),
        Err(e) => (config::Config::default(), Some(e)),
    };
    logging::init(config.log.level.as_deref());
    match &config_error {
        Some(e) => log::error!("config not used: {e}"),
        None => log::info!("config {}: server {:?}", config_path.display(), config.server.address),
    }
    log::info!("starting {target} v{}", env!("CARGO_PKG_VERSION"));
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .map_err(|e| slint::PlatformError::Other(e.to_string()))?;
    let clock: Arc<dyn Clock> = Arc::new(SystemClock);
    let descriptor = ClientDescriptor {
        target: target.into(),
        client_version: env!("CARGO_PKG_VERSION").parse().expect("package version is semver"),
        widgets_hash: "list-only".into(),
        protocol: 1,
    };
    let info = DeviceInfo {
        name: format!("MyAether {target}"),
        platform: target.into(),
        app_version: env!("CARGO_PKG_VERSION").into(),
    };
    let engine: Shared = Arc::new(Mutex::new(Engine::new(descriptor, caps(), info, store, clock)));
    let win = MainWindow::new()?;
    let handle = rt.handle().clone();
    if let Some(e) = config_error {
        win.set_status(e.into());
    }
    let (wanted, pin) = (config.server.address.clone(), config.server.server_id.clone());
    win.set_default_address(wanted.clone().unwrap_or_default().into());

    // The config file names a server: use it. A sign-in kept for that same server (and id, if pinned) is resumed.
    let saved = std::fs::read(saved_path(&data_dir))
        .ok()
        .and_then(|b| serde_json::from_slice::<Saved>(&b).ok())
        .filter(|s| wanted.as_ref().is_none_or(|a| *a == s.address) && pin.as_ref().is_none_or(|p| *p == s.server_id));
    if let (Some(address), None) = (&wanted, &saved) {
        win.set_address(address.clone().into());
        win.set_busy(true);
        let (engine, dir, address, pin) = (engine.clone(), data_dir.clone(), address.clone(), pin.clone());
        spawn_ui(&handle, &win.as_weak(), |weak| connect_flow(engine, weak, dir, address, pin));
    }
    // Pick up a server we signed in to before.
    if let Some(saved) = saved {
        win.set_address(saved.address.clone().into());
        let (engine, weak) = (engine.clone(), win.as_weak());
        spawn_ui(&handle, &weak, |weak| async move {
            let resumed = engine.lock().await.resume(&saved.address, &saved.server_id).await;
            match resumed {
                Ok(true) => show_catalog(&engine, &weak).await,
                Ok(false) => {}
                Err(e) => fail(&engine, &weak, e).await,
            }
        });
    }

    {
        let (engine, weak, h, dir, pin) = (engine.clone(), win.as_weak(), handle.clone(), data_dir.clone(), pin.clone());
        win.on_add_server(move |address: SharedString| {
            let (engine, dir, address, pin) = (engine.clone(), dir.clone(), address.to_string(), pin.clone());
            weak.unwrap().set_busy(true);
            spawn_ui(&h, &weak, |weak| connect_flow(engine, weak, dir, address, pin));
        });
    }

    {
        let (engine, weak, h) = (engine.clone(), win.as_weak(), handle.clone());
        win.on_open_page(move |id: SharedString| {
            let (engine, id) = (engine.clone(), id.to_string());
            spawn_ui(&h, &weak, |weak| async move {
                let opened = engine.lock().await.open_page(&id).await;
                let page = match opened {
                    Ok(o) => o.page,
                    Err(e) => return fail(&engine, &weak, e).await,
                };
                let title = page.title.default.clone();
                let (note, items) = match list_of(&page) {
                    None => ("This page has no list to show yet.".to_string(), vec![]),
                    Some((source, fields)) => {
                        let rows = engine.lock().await.rows(&id, source, None).await;
                        match rows {
                            Ok(r) => (String::new(), to_items(&r.data, &fields)),
                            Err(e) => return fail(&engine, &weak, e).await,
                        }
                    }
                };
                set(&weak, move |w| {
                    w.set_page_title(title.into());
                    w.set_page_note(note.into());
                    w.set_items(ModelRc::new(VecModel::from(items)));
                    w.set_status("".into());
                    w.set_screen("page".into());
                });
            });
        });
    }

    {
        let weak = win.as_weak();
        win.on_back(move || weak.unwrap().set_screen("catalog".into()));
    }

    {
        let (engine, weak, h, dir) = (engine.clone(), win.as_weak(), handle.clone(), data_dir);
        win.on_sign_out(move || {
            let (engine, dir) = (engine.clone(), dir.clone());
            spawn_ui(&h, &weak, |weak| async move {
                let out = engine.lock().await.sign_out().await;
                let _ = std::fs::remove_file(saved_path(&dir));
                match out {
                    Ok(()) => set(&weak, |w| w.set_screen("connect".into())),
                    Err(e) => fail(&engine, &weak, e).await,
                }
            });
        });
    }

    win.window().set_maximized(true); // desktop fills the screen; a no-op where the OS owns the window size
    win.run()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_show_first_two_columns_by_priority() {
        let page = nexus_page_schema::check(
            include_bytes!("../../../fixtures/derived/contracts_list/expected.json"),
        )
        .expect("fixture is valid");
        let (source, fields) = list_of(&page).expect("has a list");
        assert_eq!(source, "rows");
        assert_eq!(fields, ["number", "customer"]);
        let rows = [serde_json::json!({"number": "C-1", "customer": "Acme", "amount": 5})];
        let items = to_items(&rows, &fields);
        assert_eq!((items[0].title.as_str(), items[0].subtitle.as_str()), ("C-1", "Acme"));
        assert_eq!(cell(&rows[0], "amount"), "5");
        assert_eq!(cell(&rows[0], "missing"), "");
    }

    #[test]
    fn only_list_pages_can_open() {
        assert!(caps().widgets.contains(&Widget::List));
        assert_eq!(caps().widgets.len(), 1);
    }
}
