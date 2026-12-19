//! Slint screens plus the glue between them and `nexus_engine` (architecture.md section 4.1). Both apps call `run`.
//!
//! shortcut: the one sign-in flow is the device code (no deep link needed on Android), and the one widget drawn is a
//! list page (`List` plus its columns). `caps()` advertises only that, so the engine's compat check turns every other
//! page into "update the app" instead of drawing it wrong. Widen both together as widgets are added.

slint::include_modules!();

mod config;
mod logging;
mod profiles;
mod screens;
mod sessions;
mod steps;
#[cfg(test)]
mod setup; // build.rs uses it; here only for its tests

use std::path::PathBuf;
use std::sync::{Arc, Mutex as StdMutex};
use std::time::Duration;

use nexus_auth::{new_profile_id, Vault};
use nexus_client::DeviceInfo;
use nexus_engine::{DeviceStatus, Engine, EngineError, Joining, State};
use nexus_page_schema::{ClientCaps, Node, Page, Widget};
use nexus_platform::{Clock, SecretStore, SystemClock};
use nexus_protocol::{ClientDescriptor, Entered, EnteredNext, Start};
use serde_json::Value;
use slint::{ComponentHandle, Model, ModelRc, SharedString, VecModel, Weak};

use profiles::{same_address, Profile, Profiles};
use screens::{Back, PageGroup, PageLink};
use sessions::{lock, Session, Sessions};

/// The app's name and id, from `[app]` in `nexus.toml` at build time.
pub const APP_NAME: &str = env!("NEXUS_APP_NAME");
pub const APP_ID: &str = env!("NEXUS_APP_ID");

pub fn caps() -> ClientCaps {
    ClientCaps {
        widgets: [Widget::List].into_iter().collect(),
        devices: Default::default(),
    }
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
    let text = match e {
        EngineError::Client(nexus_client::Error::Network(_)) => "The server did not answer. Check your connection.".into(),
        // The server's own words, written for people. A fault of its own also names the request, to look it up by.
        EngineError::Client(nexus_client::Error::Api(e)) if e.status < 500 => e.message.clone(),
        EngineError::Client(nexus_client::Error::SignedOut) => "Your sign-in has ended. Sign in again.".into(),
        e => e.to_string(),
    };
    let mut letters = text.chars();
    letters.next().map(|first| first.to_uppercase().collect::<String>() + letters.as_str()).unwrap_or_default()
}

/// What the screens' callbacks share.
struct App {
    rt: tokio::runtime::Handle,
    win: Weak<MainWindow>,
    dir: PathBuf,
    store: Arc<dyn SecretStore>,
    /// The server named in the config file, or the one built in.
    default: config::Server,
    profiles: StdMutex<Profiles>,
    sessions: Sessions,
    /// Where a new profile signs in: an address, and the server id the person agreed to (NXS-SEC-02). `None` is the default
    /// server, which needs no agreement.
    chosen: StdMutex<Option<(String, String)>>,
    /// The server on the check screen, not agreed to yet.
    found: StdMutex<Option<(String, String)>>,
    /// The sign-in page of the sign-in under way.
    link: StdMutex<Option<String>>,
    /// The pages of the profile on screen, for finding one by name.
    groups: StdMutex<Vec<PageGroup>>,
    /// What is being started, and the answers so far.
    flow: StdMutex<steps::Flow>,
    /// The screen after naming a new profile.
    after_name: StdMutex<&'static str>,
}

fn ui(w: &MainWindow) -> Ui<'_> {
    w.global::<Ui>()
}

fn model<T: Clone + 'static>(rows: Vec<T>) -> ModelRc<T> {
    ModelRc::new(VecModel::from(rows))
}

fn entries(pages: &[PageLink]) -> ModelRc<Entry> {
    model(pages.iter().map(|p| Entry { id: (&p.id).into(), label: (&p.label).into(), initials: screens::initials(&p.label).into() }).collect())
}

fn show_groups(ui: &Ui, groups: &[PageGroup]) {
    ui.set_groups(model(groups.iter().map(|g| Group { label: (&g.label).into(), pages: entries(&g.pages) }).collect()));
}

impl App {
    fn profile(&self, id: &str) -> Option<Profile> {
        lock(&self.profiles).get(id).cloned()
    }

    fn current(&self) -> Option<Profile> {
        self.profile(&self.sessions.current().profile)
    }

    fn locked(&self) -> bool {
        self.default.change == Some(false)
    }

    fn is_default(&self, address: &str) -> bool {
        self.default.address.as_ref().is_some_and(|d| same_address(d, address))
    }

    /// The address the profile on screen is on, or would sign in to. Empty when nobody has named one.
    fn address(&self) -> String {
        if let Some(p) = self.current() {
            return p.address;
        }
        let chosen = lock(&self.chosen).as_ref().map(|(address, _)| address.clone());
        chosen.or_else(|| self.default.address.clone()).unwrap_or_default()
    }

    /// Change the list and save it. The change stands for this run even if it could not be saved.
    fn change(&self, f: impl FnOnce(&mut Profiles)) -> Result<(), String> {
        let saved = {
            let mut profiles = lock(&self.profiles);
            f(&mut profiles);
            profiles.save(&self.dir)
        };
        if let Err(e) = &saved {
            log::error!("{e}");
        }
        saved
    }

    /// Put the profile list and the server in use on the screen. UI thread only.
    fn show_profiles(&self, w: &MainWindow) {
        let current = self.sessions.current().profile;
        let (rows, name) = {
            let profiles = lock(&self.profiles);
            let row = |p: &Profile| ProfileRow {
                id: (&p.id).into(),
                name: (&p.name).into(),
                address: screens::shown(&p.address).into(),
                initials: screens::initials(&p.name).into(),
                active: p.id == current,
            };
            (profiles.list.iter().map(row).collect(), profiles.get(&current).map(|p| p.name.clone()).unwrap_or_default())
        };
        let (ui, address) = (ui(w), self.address());
        ui.set_profiles(model(rows));
        ui.set_active_initials(screens::initials(&name).into());
        ui.set_active_name((&name).into());
        ui.set_new_name(name.into());
        ui.set_server(screens::shown(&address).into());
        ui.set_own_server(!address.is_empty() && !self.is_default(&address));
    }

    /// Show a profile, or the first steps for a new one. UI thread only, like everything that starts a session: nothing of
    /// the last profile can be drawn after its screen was cleared here.
    fn open(self: &Arc<Self>, w: &MainWindow, profile: Option<Profile>) {
        let id = profile.as_ref().map_or_else(new_profile_id, |p| p.id.clone());
        self.sessions.start(&id);
        (*lock(&self.chosen), *lock(&self.found), *lock(&self.link)) = (None, None, None);
        lock(&self.groups).clear();
        *lock(&self.after_name) = "shell";
        let ui = ui(w);
        for empty in [Ui::set_page_id, Ui::set_page_title, Ui::set_page_note, Ui::set_user_code, Ui::set_code_url, Ui::set_status, Ui::set_typed, Ui::set_query, Ui::set_code] {
            empty(&ui, SharedString::new());
        }
        for off in [Ui::set_sheet, Ui::set_about, Ui::set_busy, Ui::set_waiting, Ui::set_checking, Ui::set_creating, Ui::set_can_add, Ui::set_can_delete] {
            off(&ui, false);
        }
        ui.set_groups(ModelRc::default());
        ui.set_slots(ModelRc::default());
        ui.set_shortcuts(ModelRc::default());
        ui.set_items(ModelRc::default());
        ui.set_page_count(0);
        ui.set_tab("home".into());
        ui.set_adding(profile.is_none() && !lock(&self.profiles).list.is_empty());
        self.show_profiles(w);
        if profile.is_some() {
            let saved = self.change(|p| p.active = Some(id));
            self.reach(w);
            if let Err(e) = saved {
                ui.set_status(e.into());
            }
        } else {
            let step = if !ui.get_adding() { "welcome" } else if self.locked() { "sign-in" } else { "server" };
            ui.set_screen(step.into());
            self.show_offers(w, true);
            if step == "welcome" {
                self.ask_about_sign_up();
            }
        }
    }

    fn show_offers(&self, w: &MainWindow, sign_up: bool) {
        let buttons = w.global::<Setup>().get_buttons().iter().map(|b| (b.action.into(), b.label.into(), b.style.into())).collect();
        ui(w).set_offers(model(screens::offers(buttons, self.locked(), sign_up).into_iter().map(|(a, l, s)| Offer { action: a.into(), label: l.into(), style: s.into() }).collect()));
    }

    /// Take "Create account" off the welcome screen where nobody can sign up. Quiet: a server that does not answer leaves it,
    /// and pressing it then says what is wrong.
    fn ask_about_sign_up(self: &Arc<Self>) {
        let (ctx, address) = (self.ctx(), self.address());
        if address.is_empty() {
            return;
        }
        self.spawn(async move {
            let mut engine = ctx.session.engine.lock().await;
            if engine.add_server(&address).await.is_ok() {
                let (app, open) = (ctx.app.clone(), engine.sign_up().is_some());
                ctx.set(move |w, _| app.show_offers(w, open));
            }
        });
    }

    /// Reach the server of the saved profile on screen.
    fn reach(self: &Arc<Self>, w: &MainWindow) {
        let ui = ui(w);
        ui.set_status("".into());
        ui.set_busy(true);
        ui.set_screen("opening".into());
        self.spawn(open_flow(self.ctx()));
    }

    fn go(&self, w: &MainWindow, screen: &str) {
        let ui = ui(w);
        ui.set_status("".into());
        ui.set_busy(false);
        ui.set_screen(screen.into());
    }

    /// Give up what the step on screen still has under way: its answer is not drawn any more.
    fn stop(&self, w: &MainWindow) {
        self.sessions.start(&self.sessions.current().profile);
        *lock(&self.link) = None;
        ui(w).set_waiting(false);
        ui(w).set_checking(false);
    }

    /// One step back. `false`: there is none.
    fn back(self: &Arc<Self>, w: &MainWindow) -> bool {
        let ui = ui(w);
        if ui.get_sheet() {
            ui.set_sheet(false);
            return true;
        }
        if ui.get_about() {
            ui.set_about(false);
            return true;
        }
        let screen = ui.get_screen();
        if screen == "shell" {
            let to = match ui.get_tab().as_str() {
                "page" => ui.get_from(),
                "about" => "menu".into(),
                "menu" => "home".into(),
                _ => return false,
            };
            ui.set_tab(to);
            return true;
        }
        if screen == "why" && ui.get_has_organization() {
            self.go(w, "shell");
            return true;
        }
        if screen == "step" && lock(&self.flow).back() {
            ui.set_status("".into());
            show_step(&ui, &lock(&self.flow));
            return true;
        }
        let (known, locked) = (self.current().is_some(), self.locked());
        match screens::back(&screen, known, ui.get_adding(), locked) {
            Back::Nowhere => return false,
            Back::Profiles => ui.set_sheet(true),
            Back::Leave => self.open(w, lock_first(&self.profiles)),
            Back::To(to) => {
                // The code screen goes back to a sign-in that is still under way, and the start screens are past it.
                if !["code", "join", "step"].contains(&screen.as_str()) {
                    self.stop(w);
                }
                self.go(w, to);
                self.show_profiles(w); // the check screen showed another server
            }
        }
        true
    }

    fn ctx(self: &Arc<Self>) -> Ctx {
        Ctx { app: self.clone(), session: self.sessions.current() }
    }

    fn spawn(&self, f: impl std::future::Future<Output = ()> + Send + 'static) {
        self.rt.spawn(f);
    }
}

fn lock_first(profiles: &StdMutex<Profiles>) -> Option<Profile> {
    lock(profiles).first().cloned()
}

/// What a step runs for: one session. Once the person has switched away, nothing it finds is drawn.
#[derive(Clone)]
struct Ctx {
    app: Arc<App>,
    session: Session,
}

impl Ctx {
    fn live(&self) -> bool {
        self.app.sessions.is_current(&self.session)
    }

    fn set(&self, f: impl FnOnce(&MainWindow, Ui) + Send + 'static) {
        let ctx = self.clone();
        let _ = self.app.win.upgrade_in_event_loop(move |w| {
            if ctx.live() {
                f(&w, ui(&w))
            }
        });
    }
}

async fn show_catalog(ctx: &Ctx) {
    if !ctx.live() {
        return;
    }
    let (result, sign_up) = {
        let mut engine = ctx.session.engine.lock().await;
        (engine.catalog().await, engine.sign_up().cloned())
    };
    match result {
        Ok(catalog) => {
            let groups = catalog.as_ref().map(screens::groups);
            let app = ctx.app.clone();
            ctx.set(move |_, ui| {
                // Nothing new: what is held still stands.
                let groups = groups.unwrap_or_else(|| lock(&app.groups).clone());
                let pages = screens::pages(&groups);
                ui.set_has_organization(true);
                ui.set_can_add(sign_up.as_ref().is_some_and(|s| !s.choices.is_empty()));
                ui.set_can_delete(sign_up.is_some());
                ui.set_page_count(pages.len() as i32);
                ui.set_slots(entries(screens::slots(&pages)));
                ui.set_shortcuts(entries(screens::shortcuts(&pages)));
                show_groups(&ui, &groups);
                *lock(&app.groups) = groups;
                ui.set_busy(false);
                // A new profile is being named meanwhile; that screen leads here by itself.
                if ui.get_screen() != "named" {
                    ui.set_status("".into());
                    ui.set_screen("shell".into());
                }
            });
        }
        Err(e) if e.no_organization() => start_flow(ctx, false).await,
        Err(e) => fail(ctx, e).await,
    }
}

/// The pages, or first the question what to do, for someone in no organization or with a new account (`created`).
async fn start_flow(ctx: &Ctx, created: bool) {
    let (asked, can_delete) = {
        let mut engine = ctx.session.engine.lock().await;
        (engine.start().await, engine.sign_up().is_some())
    };
    let start = match asked {
        Ok(start) => start,
        Err(e) => return fail(ctx, e).await,
    };
    if !screens::asks_why(&start, created) {
        // Boxed: `show_catalog` comes back here for someone in no organization.
        return Box::pin(show_catalog(ctx)).await;
    }
    let app = ctx.app.clone();
    ctx.set(move |_, ui| {
        show_start(&ui, start);
        ui.set_can_delete(can_delete);
        ui.set_busy(false);
        ui.set_status("".into());
        *lock(&app.after_name) = "why";
        if ui.get_screen() != "named" {
            ui.set_screen("why".into());
        }
    });
}

fn show_start(ui: &Ui, start: Start) {
    ui.set_has_organization(start.has_organization);
    let card = |way: nexus_protocol::Way| {
        let (icon, has_icon) = icon(&way.icon);
        Choice { id: way.id.into(), label: way.label.into(), words: way.words.into(), icon, has_icon, on: way.to == "join" }
    };
    ui.set_ways(model(start.ways.into_iter().filter(|way| matches!(way.to.as_str(), "join" | "organization")).map(card).collect()));
    let row = |i: nexus_protocol::Invitation| Invite {
        id: i.id.into(),
        name: i.organization.unwrap_or_else(|| "An organization".into()).into(),
        words: i.role_label.map_or_else(|| "Invited you".into(), |role| format!("Invited you as {role}")).into(),
    };
    ui.set_invitations(model(start.invitations.into_iter().map(row).collect()));
}

/// From the menu: what can be joined or started now.
async fn add_flow(ctx: Ctx) {
    let asked = ctx.session.engine.lock().await.start().await;
    match asked {
        Ok(start) => ctx.set(move |_, ui| {
            show_start(&ui, start);
            ui.set_busy(false);
            ui.set_screen("why".into());
        }),
        Err(e) => fail(&ctx, e).await,
    }
}

async fn steps_flow(ctx: Ctx, way: String) {
    let asked = ctx.session.engine.lock().await.steps(&way).await;
    match asked {
        Ok(flow) => {
            let app = ctx.app.clone();
            ctx.set(move |_, ui| {
                let mut held = lock(&app.flow);
                *held = steps::Flow::new(way, flow);
                show_step(&ui, &held);
                ui.set_busy(false);
                ui.set_screen("step".into());
            })
        }
        Err(e) => fail(&ctx, e).await,
    }
}

/// An icon the server sent. What is not plain shapes is left out.
fn icon(svg: &str) -> (slint::Image, bool) {
    let image = steps::plain_svg(svg).and_then(|svg| slint::Image::load_from_svg_data(svg.as_bytes()).ok());
    (image.clone().unwrap_or_default(), image.is_some())
}

/// Show the step the person is on. Questions already on screen stay where they are, so typing is not interrupted.
fn show_step(ui: &Ui, flow: &steps::Flow) {
    let Some((step, fields)) = flow.current() else { return };
    let rows: Vec<Ask> = fields
        .iter()
        .map(|field| Ask {
            id: (&field.id).into(),
            label: (&field.label).into(),
            help: field.help.clone().unwrap_or_default().into(),
            kind: (&field.kind).into(),
            value: flow.value(&field.id).into(),
            on: flow.on(&field.id),
            searched: steps::searched(field),
            options: model(
                flow.options(field)
                    .into_iter()
                    .map(|option| {
                        let (icon, has_icon) = icon(option.icon.as_deref().unwrap_or_default());
                        Choice { id: (&option.id).into(), label: (&option.label).into(), words: option.words.clone().unwrap_or_default().into(), icon, has_icon, on: flow.is_on(&field.id, &option.id) }
                    })
                    .collect(),
            ),
        })
        .collect();
    let held = ui.get_asks();
    if held.iter().map(|a| a.id).eq(rows.iter().map(|a| a.id.clone())) {
        for (at, row) in rows.into_iter().enumerate() {
            held.set_row_data(at, row);
        }
    } else {
        ui.set_asks(model(rows));
    }
    ui.set_step_title((&step.title).into());
    ui.set_step_words((&step.words).into());
    ui.set_step_button(if flow.last() { (&flow.submit).into() } else { "Continue".into() });
    ui.set_step_last(flow.last());
    ui.set_step_ready(flow.complete());
}

async fn join_flow(ctx: Ctx, by: Joining) {
    let answer = ctx.session.engine.lock().await.join(by).await;
    entered(ctx, answer).await
}

async fn create_flow(ctx: Ctx, way: String, answers: serde_json::Map<String, Value>) {
    let answer = ctx.session.engine.lock().await.start_way(&way, &answers).await;
    entered(ctx, answer).await
}

/// The person is in an organization now: open it, or say what it takes to.
async fn entered(ctx: Ctx, answer: Result<Entered, EngineError>) {
    let Entered { organization, next, apps_failed } = match answer {
        Ok(entered) => entered,
        Err(e) => return fail(&ctx, e).await,
    };
    let name = organization.name;
    match next {
        EnteredNext::Open => {
            let app = ctx.app.clone();
            ctx.set(move |w, _| {
                *lock(&app.after_name) = "shell";
                // A profile made before there was a business is named after the server; a name the person typed stays.
                let id = &app.sessions.current().profile;
                let _ = app.change(|p| p.name_after(id, app.default.label.as_deref(), &name)); // `change` logs what went wrong
                app.show_profiles(w);
            });
            show_catalog(&ctx).await;
            if apps_failed {
                ctx.set(|_, ui| ui.set_status("Not every app could be added or set up. Ask an administrator of this server about it.".into()));
            }
        }
        EnteredNext::SignIn => {
            // The sign-in this app has will never open it, so a new one takes its place.
            if let Err(e) = ctx.session.engine.lock().await.sign_out().await {
                log::warn!("the old sign-in was not closed: {e}");
            }
            ctx.set(move |_, ui| {
                ui.set_creating(false);
                ui.set_busy(false);
                ui.set_status(format!("{name} asks for a second step when you sign in. Sign in again to open it.").into());
                ui.set_screen("sign-in".into());
            });
        }
        EnteredNext::AddProfile => {
            let (app, profile) = (ctx.app.clone(), ctx.app.profile(&ctx.session.profile));
            ctx.set(move |w, _| {
                let Some(profile) = profile else { return };
                app.open(w, None);
                *lock(&app.chosen) = Some((profile.address, profile.server_id));
                app.show_profiles(w);
                app.go(w, "sign-in");
                ui(w).set_status(format!("You are in {name} now. It needs a profile of its own: sign in, and choose {name} in the browser before you approve.").into());
            });
        }
    }
}

/// An error back to the person; a locked app goes back to sign-in.
async fn fail(ctx: &Ctx, e: EngineError) {
    let locked = matches!(ctx.session.engine.lock().await.state(), State::Locked { .. });
    let text = message(&e);
    log::warn!("shown to the person: {text} ({e})");
    let app = ctx.app.clone();
    ctx.set(move |_, ui| {
        *lock(&app.link) = None;
        ui.set_busy(false);
        ui.set_waiting(false);
        ui.set_checking(false);
        ui.set_status(text.into());
        if locked || ui.get_screen() == "code" {
            ui.set_sheet(false);
            ui.set_screen("sign-in".into());
        }
    });
}

/// Open a saved profile. Its server must be the one it was made for (NXS-SEC-02).
async fn open_flow(ctx: Ctx) {
    let Some(p) = ctx.app.profile(&ctx.session.profile) else { return };
    let mut engine = ctx.session.engine.lock().await;
    let reached = engine.resume(&p.address, &p.server_id).await;
    let screen = screens::after_opening(engine.state());
    drop(engine);
    match reached {
        Ok(true) => show_catalog(&ctx).await,
        Ok(false) => ctx.set(move |_, ui| {
            ui.set_busy(false);
            ui.set_screen(screen.into());
        }),
        Err(e) => fail(&ctx, e).await,
    }
}

/// Ask a typed server who it is, for the person to agree to.
async fn check_flow(ctx: Ctx, address: String) {
    let found = ctx.session.engine.lock().await.add_server(&address).await;
    let id = match found {
        Ok(id) => id,
        Err(e) => return fail(&ctx, e).await,
    };
    let app = ctx.app.clone();
    ctx.set(move |_, ui| {
        ui.set_busy(false);
        ui.set_server(screens::shown(&address).into());
        ui.set_check_id(screens::short_id(&id).into());
        ui.set_encrypted(address.to_ascii_lowercase().starts_with("https://"));
        ui.set_screen("check".into());
        *lock(&app.found) = Some((address, id));
    });
}

enum Reached {
    /// The sign-in kept on this device still works.
    SignedIn,
    Ready,
    /// Another server answered than the one this app or this person agreed to (NXS-SEC-02).
    Another,
}

async fn reach_for_sign_in(ctx: &Ctx, address: &str) -> Result<Reached, EngineError> {
    let app = &ctx.app;
    let mut engine = ctx.session.engine.lock().await;
    if let Some(p) = app.profile(&ctx.session.profile) {
        return Ok(if engine.resume(&p.address, &p.server_id).await? { Reached::SignedIn } else { Reached::Ready });
    }
    let pin = match &*lock(&app.chosen) {
        Some((_, id)) => Some(id.clone()),
        None => app.default.server_id.clone(),
    };
    let found = engine.add_server(address).await?;
    if pin.is_some_and(|p| p != found) {
        log::error!("server id {found} is not the expected one: not signing in");
        return Ok(Reached::Another);
    }
    Ok(Reached::Ready)
}

/// Sign in with the device code. `creating`: the page makes an account first.
/// `browser`: open the page on this device; otherwise show the code for another one.
async fn sign_in_flow(ctx: Ctx, address: String, browser: bool, creating: bool) {
    match reach_for_sign_in(&ctx, &address).await {
        Ok(Reached::SignedIn) => return show_catalog(&ctx).await,
        Ok(Reached::Another) => {
            return ctx.set(|_, ui| {
                ui.set_busy(false);
                ui.set_status("Another server answered at this address, not the one expected. Do not sign in. Ask the person who runs it.".into());
            });
        }
        Ok(Reached::Ready) => {}
        Err(e) => return fail(&ctx, e).await,
    }
    if !ctx.live() {
        return;
    }
    if creating && ctx.session.engine.lock().await.sign_up().is_none() {
        return ctx.set(|_, ui| {
            ui.set_busy(false);
            ui.set_status("People cannot create their own account on this server. Ask the person who runs it for one, then log in.".into());
        });
    }
    let begun = ctx.session.engine.lock().await.begin_device_sign_in().await;
    let shown = match begun {
        Ok(s) => s,
        Err(e) => return fail(&ctx, e).await,
    };
    let mut plain = shown.url.clone();
    plain.set_query(None);
    let (code, url, link) = (shown.user_code.clone(), screens::shown(plain.as_str()).to_string(), if creating { screens::create_account_url(&shown.url) } else { shown.url.clone() }.to_string());
    let app = ctx.app.clone();
    ctx.set(move |_, ui| {
        ui.set_user_code(code.into());
        ui.set_code_url(url.into());
        ui.set_status("".into());
        ui.set_busy(false);
        ui.set_waiting(true);
        *lock(&app.link) = Some(link.clone());
        if browser {
            open_browser(&app, link);
        } else {
            ui.set_screen("code".into());
        }
    });
    let mut wait = shown.interval.max(1);
    let mut left = shown.expires_in;
    while left > 0 {
        tokio::time::sleep(Duration::from_secs(wait)).await;
        if !ctx.live() {
            return;
        }
        left = left.saturating_sub(wait);
        let polled = ctx.session.engine.lock().await.poll_device_sign_in().await;
        match polled {
            Ok(DeviceStatus::Done) => return signed_in(ctx, address, creating).await,
            Ok(DeviceStatus::Pending) => ctx.set(|_, ui| {
                if ui.get_checking() {
                    ui.set_checking(false);
                    ui.set_status("It is not approved yet. Approve it in the browser first.".into());
                }
            }),
            Ok(DeviceStatus::SlowDown) => wait += 5,
            // A phone often loses its connection while the person is in the browser. The code is still good: ask again.
            Err(EngineError::Client(nexus_client::Error::Network(e))) => {
                log::warn!("asking again: {e}");
                ctx.set(|_, ui| ui.set_checking(false));
            }
            Err(e) => return fail(&ctx, e).await,
        }
    }
    let app = ctx.app.clone();
    ctx.set(move |w, ui| {
        app.stop(w);
        ui.set_status("The code ran out. Try again.".into());
        ui.set_screen("sign-in".into());
    });
}

async fn signed_in(ctx: Ctx, address: String, creating: bool) {
    let server_id = match ctx.session.engine.lock().await.state() {
        State::Active { server_id } => server_id.clone(),
        _ => String::new(),
    };
    // Kept even if the person has just switched away: its sign-in is in the secret store now.
    let (id, live, app) = (&ctx.session.profile, ctx.live(), &ctx.app);
    let new = app.profile(id).is_none();
    let label = app.default.label.as_deref().filter(|_| app.is_default(&address));
    let saved = app.change(|p| {
        p.signed_in(id, &address, &server_id, label);
        if live {
            p.active = Some(id.clone());
        }
    });
    let list = ctx.app.clone();
    let _ = ctx.app.win.upgrade_in_event_loop(move |w| list.show_profiles(&w));
    let app = ctx.app.clone();
    ctx.set(move |_, ui| {
        *lock(&app.link) = None;
        ui.set_waiting(false);
        ui.set_checking(false);
        ui.set_status("".into());
        ui.set_busy(true);
        ui.set_screen(if new { "named" } else { "opening" }.into());
    });
    if creating {
        start_flow(&ctx, true).await;
    } else {
        show_catalog(&ctx).await;
    }
    if let Err(e) = saved {
        ctx.set(move |_, ui| ui.set_status(e.into()));
    }
}

/// Open the sign-in page in this device's browser; if that fails, show the code for another one.
fn open_browser(app: &Arc<App>, link: String) {
    let ctx = app.ctx();
    app.rt.spawn_blocking(move || {
        if let Err(e) = webbrowser::open(&link) {
            log::warn!("the browser did not open: {e}");
            ctx.set(|_, ui| {
                ui.set_status("The browser did not open. Use this code instead.".into());
                ui.set_screen("code".into());
            });
        }
    });
}

async fn open_page(ctx: Ctx, id: String) {
    let loaded = load_page(&ctx, &id).await;
    let drawn = match loaded {
        Ok(Some(page)) => Ok(page),
        Ok(None) => return,
        Err(e) if matches!(ctx.session.engine.lock().await.state(), State::Locked { .. }) => return fail(&ctx, e).await,
        Err(e) => Err(message(&e)),
    };
    ctx.set(move |_, ui| {
        // The person may have opened another page since.
        if ui.get_page_id() != id.as_str() {
            return;
        }
        ui.set_busy(false);
        match drawn {
            Ok((title, note, items)) => {
                ui.set_page_title(title.into());
                ui.set_page_note(note.into());
                ui.set_items(model(items));
            }
            Err(e) if ui.get_tab() == "page" => ui.set_status(e.into()),
            Err(_) => {}
        }
    });
}

type Drawn = (String, String, Vec<Item>);

async fn load_page(ctx: &Ctx, id: &str) -> Result<Option<Drawn>, EngineError> {
    let page = ctx.session.engine.lock().await.open_page(id).await?.page;
    let title = page.title.default.clone();
    let Some((source, fields)) = list_of(&page) else {
        return Ok(Some((title, "This page has no list to show yet.".into(), vec![])));
    };
    if !ctx.live() {
        return Ok(None);
    }
    let rows = ctx.session.engine.lock().await.rows(id, source, None).await?;
    Ok(Some((title, String::new(), to_items(&rows.data, &fields))))
}

/// Sign out of the profile on screen and take it off the list; the next one opens. Other profiles are not touched.
async fn sign_out(ctx: Ctx) {
    let Some(profile) = ctx.app.profile(&ctx.session.profile) else { return };
    let mut engine = ctx.session.engine.lock().await;
    let told = engine.sign_out().await.map_err(|e| message(&e));
    // The engine clears only a sign-in it has opened. One whose server was never reached goes here.
    let cleared = Vault::new(ctx.app.store.clone(), &profile.server_id, &profile.id).and_then(|v| v.clear()).map_err(|e| format!("{e:?}"));
    drop(engine);
    if let Err(e) = told.and(cleared) {
        log::error!("signing out: {e}");
        return ctx.set(move |_, ui| ui.set_status(e.into()));
    }
    let saved = ctx.app.change(|p| p.remove(&profile.id));
    let (app, win) = (ctx.app.clone(), ctx.app.win.clone());
    let _ = win.upgrade_in_event_loop(move |w| {
        if ctx.live() {
            app.open(&w, lock_first(&app.profiles));
        } else {
            app.show_profiles(&w);
        }
        if let Err(e) = saved {
            ui(&w).set_status(e.into());
        }
    });
}

/// Build the window, wire it to the saved profiles and run until it closes. `data_dir` holds the list of profiles;
/// `config_path` is the optional `config.toml` (see `config`) that points the app at a server without typing.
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
    log::info!("starting {APP_NAME} for {target} v{}", env!("CARGO_PKG_VERSION"));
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
        name: format!("{APP_NAME} {target}"),
        platform: target.into(),
        app_version: env!("CARGO_PKG_VERSION").into(),
    };
    let (profiles, profiles_error) = profiles::load(&data_dir, store.clone());
    let engine_store = store.clone();
    let make = move |profile: &str| Engine::new(descriptor.clone(), caps(), info.clone(), engine_store.clone(), profile, clock.clone());
    let win = MainWindow::new()?;
    let named = config.server.address.is_some();
    let default = config.server.or(config::Server::built_in());
    // The config file names a server that no profile is on: start at the welcome screen for it, whatever else is saved.
    let wanted = named && default.address.as_ref().is_some_and(|a| {
        !profiles.list.iter().any(|p| same_address(&p.address, a) && default.server_id.as_ref().is_none_or(|id| *id == p.server_id))
    });
    let app = Arc::new(App {
        rt: rt.handle().clone(),
        win: win.as_weak(),
        dir: data_dir,
        store,
        default,
        profiles: StdMutex::new(profiles),
        sessions: Sessions::new(&new_profile_id(), make),
        chosen: StdMutex::default(),
        found: StdMutex::default(),
        link: StdMutex::default(),
        groups: StdMutex::default(),
        flow: StdMutex::default(),
        after_name: StdMutex::new("shell"),
    });
    {
        let ui = ui(&win);
        ui.set_version(env!("CARGO_PKG_VERSION").into());
        ui.set_locked(app.locked());
        ui.set_default_server(screens::shown(app.default.address.as_deref().unwrap_or_default()).into());
    }
    wire(&win, &app);
    if wanted {
        app.open(&win, None);
        ui(&win).set_adding(false);
        ui(&win).set_screen("welcome".into());
        if !lock(&app.profiles).list.is_empty() {
            app.ask_about_sign_up(); // `open` asked already when it led to the welcome screen itself
        }
    } else {
        app.open(&win, lock_first(&app.profiles));
    }
    if let Some(e) = config_error.or(profiles_error) {
        ui(&win).set_status(e.into());
    }

    win.window().set_maximized(true); // desktop fills the screen; a no-op where the OS owns the window size
    win.run()
}

/// Give each callback of the screens its answer.
fn wire(win: &MainWindow, app: &Arc<App>) {
    let ui = ui(win);
    // Every callback needs the app and the window.
    macro_rules! on {
        ($name:ident, |$a:ident, $w:ident $(, $arg:ident: $ty:ty)*| $body:expr) => {{
            let (app, weak) = (app.clone(), win.as_weak());
            ui.$name(move |$($arg: $ty),*| {
                let ($a, $w) = (&app, &weak.unwrap());
                $body
            });
        }};
    }
    on!(on_act, |a, w, action: SharedString| match action.as_str() {
        "sign_in" | "sign_up" => {
            crate::ui(w).set_creating(action == "sign_up");
            a.go(w, if a.address().is_empty() { "server" } else { "sign-in" })
        }
        "change_server" if !a.locked() => a.go(w, "server"),
        "about" => crate::ui(w).set_about(true),
        other => log::warn!("nothing does {other:?} yet"),
    });
    on!(on_back, |a, w| a.back(w));
    on!(on_use_server, |a, w, typed: SharedString| {
        let ui = crate::ui(w);
        match screens::typed_address(&typed) {
            Ok(address) if a.is_default(&address) => ui.invoke_use_default_server(),
            Ok(_) if a.locked() => ui.set_status("This app is for one server only.".into()),
            Ok(address) => {
                ui.set_status("".into());
                ui.set_busy(true);
                a.spawn(check_flow(a.ctx(), address));
            }
            Err(e) => ui.set_status(e.into()),
        }
    });
    on!(on_use_default_server, |a, w| {
        a.stop(w);
        *lock(&a.chosen) = None;
        a.show_profiles(w);
        a.go(w, if crate::ui(w).get_adding() { "sign-in" } else { "welcome" });
    });
    on!(on_accept_server, |a, w| {
        let Some(found) = lock(&a.found).take() else { return };
        *lock(&a.chosen) = Some(found);
        a.show_profiles(w);
        // With no default server the person came here by Log in, so that is what comes next.
        let to_sign_in = crate::ui(w).get_adding() || a.default.address.is_none();
        a.go(w, if to_sign_in { "sign-in" } else { "welcome" });
    });
    on!(on_sign_in, |a, w, browser: bool| {
        let ui = crate::ui(w);
        let link = lock(&a.link).clone();
        match link {
            Some(link) if browser => open_browser(a, link),
            Some(_) => a.go(w, "code"),
            None => {
                ui.set_status("".into());
                ui.set_busy(true);
                a.spawn(sign_in_flow(a.ctx(), a.address(), browser, ui.get_creating()));
            }
        }
    });
    on!(on_retry, |a, w| a.reach(w));
    on!(on_open_profile, |a, w, id: SharedString| {
        if a.sessions.current().profile == id.as_str() {
            crate::ui(w).set_sheet(false);
        } else if let Some(profile) = a.profile(&id) {
            a.open(w, Some(profile));
        }
    });
    on!(on_add_profile, |a, w| a.open(w, None));
    on!(on_rename_profile, |a, w, name: SharedString| {
        let id = a.sessions.current().profile;
        crate::ui(w).set_status(a.change(|p| p.rename(&id, &name)).err().unwrap_or_default().into());
        a.show_profiles(w);
    });
    on!(on_name_profile, |a, w, name: SharedString| {
        let ui = crate::ui(w);
        ui.invoke_rename_profile(name);
        ui.set_screen((*lock(&a.after_name)).into());
    });
    on!(on_start, |a, w| {
        crate::ui(w).set_status("".into());
        crate::ui(w).set_busy(true);
        a.spawn(add_flow(a.ctx()));
    });
    on!(on_choose, |a, w, way: SharedString| {
        let ui = crate::ui(w);
        ui.set_status("".into());
        if ui.get_ways().iter().any(|one| one.id == way && one.on) {
            return a.go(w, "join");
        }
        ui.set_busy(true);
        a.spawn(steps_flow(a.ctx(), way.into()));
    });
    on!(on_use_code, |a, w, code: SharedString| {
        let ui = crate::ui(w);
        if code.trim().is_empty() {
            return ui.set_status("Enter the code of your invitation.".into());
        }
        ui.set_status("".into());
        ui.set_busy(true);
        a.spawn(join_flow(a.ctx(), Joining::Code(code.trim().into())));
    });
    on!(on_accept_invitation, |a, w, id: SharedString| {
        crate::ui(w).set_status("".into());
        crate::ui(w).set_busy(true);
        a.spawn(join_flow(a.ctx(), Joining::Listed(id.into())));
    });
    on!(on_write, |a, w, id: SharedString, text: SharedString| {
        let mut flow = lock(&a.flow);
        flow.write(&id, &text);
        // Only the button: the field being typed in already shows what was typed.
        crate::ui(w).set_step_ready(flow.complete());
    });
    on!(on_press_option, |a, w, id: SharedString, option: SharedString| {
        let mut flow = lock(&a.flow);
        flow.press(&id, &option);
        show_step(&crate::ui(w), &flow);
    });
    on!(on_search_options, |a, w, id: SharedString, text: SharedString| {
        let mut flow = lock(&a.flow);
        flow.search(&id, &text);
        show_step(&crate::ui(w), &flow);
    });
    on!(on_step_next, |a, w| {
        let ui = crate::ui(w);
        let mut flow = lock(&a.flow);
        ui.set_status("".into());
        if !flow.last() {
            flow.next();
            return show_step(&ui, &flow);
        }
        ui.set_busy(true);
        a.spawn(create_flow(a.ctx(), flow.way.clone(), flow.answers()));
    });
    // In the browser: deleting asks for the password, which this app never sees (NXS-SEC-06).
    on!(on_delete_account, |a, _w| {
        let link = format!("{}/web/profile#delete-account", a.address().trim_end_matches('/'));
        a.rt.spawn_blocking(move || webbrowser::open(&link).unwrap_or_else(|e| log::warn!("the browser did not open: {e}")));
    });
    on!(on_sign_out, |a, _w| a.spawn(sign_out(a.ctx())));
    on!(on_open_page, |a, w, id: SharedString| {
        let ui = crate::ui(w);
        if ui.get_tab() != "page" {
            ui.set_from(ui.get_tab());
        }
        let title = screens::pages(&lock(&a.groups)).into_iter().find(|p| p.id == id.as_str()).map(|p| p.label).unwrap_or_default();
        ui.set_page_id(id.clone());
        ui.set_page_title(title.into());
        ui.set_page_note("".into());
        ui.set_items(ModelRc::default());
        ui.set_status("".into());
        ui.set_busy(true);
        ui.set_tab("page".into());
        a.spawn(open_page(a.ctx(), id.to_string()));
    });
    on!(on_find, |a, w, query: SharedString| show_groups(&crate::ui(w), &screens::find(&lock(&a.groups), &query)));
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
