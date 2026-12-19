//! What goes where on the screens, decided without any of them: so it can be tested without a window.

use nexus_engine::State;
use nexus_protocol::{Catalog, Start};
use url::Url;

/// Pages in the bar beside Home and Menu. shortcut: the first ones the server lists, until pages carry a priority (step 6).
const SLOTS: usize = 3;
const SHORTCUTS: usize = 8;

/// What this version of the app can do from the welcome screen. `browse_shops` and `scan` join when they are built;
/// until then a button for them is left off.
const OFFERED: &[&str] = &["sign_up", "sign_in", "change_server", "about"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PageLink {
    pub id: String,
    pub label: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PageGroup {
    pub label: String,
    pub pages: Vec<PageLink>,
}

/// The groups of the page list with the pages this account can open. A group with none is left out.
pub fn groups(catalog: &Catalog) -> Vec<PageGroup> {
    let link = |id: &String| catalog.pages.iter().find(|p| p.id == *id).map(|p| PageLink { id: p.id.clone(), label: p.title.default.clone() });
    catalog
        .groups
        .iter()
        .map(|g| PageGroup { label: g.label.clone(), pages: g.pages.iter().filter_map(link).collect() })
        .filter(|g: &PageGroup| !g.pages.is_empty())
        .collect()
}

/// Each page once, in the server's order: a page may be in more than one group.
pub fn pages(groups: &[PageGroup]) -> Vec<PageLink> {
    let mut seen = std::collections::HashSet::new();
    groups.iter().flat_map(|g| &g.pages).filter(|p| seen.insert(p.id.as_str())).cloned().collect()
}

/// A slot with no page is left out, so no button leads nowhere.
pub fn slots(pages: &[PageLink]) -> &[PageLink] {
    &pages[..pages.len().min(SLOTS)]
}

pub fn shortcuts(pages: &[PageLink]) -> &[PageLink] {
    &pages[..pages.len().min(SHORTCUTS)]
}

/// The pages whose name, or whose group's name, has these words.
pub fn find(groups: &[PageGroup], query: &str) -> Vec<PageGroup> {
    let query = query.trim().to_lowercase();
    let has = |label: &str| label.to_lowercase().contains(&query);
    groups
        .iter()
        .map(|g| PageGroup { label: g.label.clone(), pages: g.pages.iter().filter(|p| has(&p.label) || has(&g.label)).cloned().collect() })
        .filter(|g| !g.pages.is_empty())
        .collect()
}

/// The first letters of the first two words.
pub fn initials(name: &str) -> String {
    let letters = name.split(|c: char| !c.is_alphanumeric()).filter_map(|w| w.chars().next());
    letters.take(2).flat_map(char::to_uppercase).collect()
}

/// The screen for what the engine found when it reached a saved profile's server.
pub fn after_opening(state: &State) -> &'static str {
    match state {
        State::Active { .. } => "shell",
        State::Locked { .. } | State::Discovered { .. } => "sign-in",
        State::NoServer => "opening",
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Back {
    To(&'static str),
    /// Show the profiles: this one is saved, so there is no earlier step.
    Profiles,
    /// Stop adding a profile and open the last one.
    Leave,
    Nowhere,
}

/// Where Back leads before the shell. `known`: the profile is already saved. `adding`: there are others to go back to.
pub fn back(screen: &str, known: bool, adding: bool, locked: bool) -> Back {
    match screen {
        "server" if adding => Back::Leave,
        "server" => Back::To("welcome"),
        "check" => Back::To("server"),
        "sign-in" if known => Back::Profiles,
        "sign-in" if adding && locked => Back::Leave,
        "sign-in" if adding => Back::To("server"),
        "sign-in" => Back::To("welcome"),
        "code" => Back::To("sign-in"),
        "opening" | "why" => Back::Profiles,
        "join" | "step" => Back::To("why"),
        _ => Back::Nowhere,
    }
}

/// The welcome buttons that work in this app, as (action, label, style). One of them always stands out.
/// `sign_up`: the server lets people sign up, or has not been asked yet.
pub fn offers(all: Vec<(String, String, String)>, locked: bool, sign_up: bool) -> Vec<(String, String, String)> {
    let works = |action: &str| OFFERED.contains(&action) && !(locked && action == "change_server") && (sign_up || action != "sign_up");
    let mut shown: Vec<_> = all.into_iter().filter(|(action, ..)| works(action)).collect();
    if shown.iter().all(|(_, _, style)| style != "primary") {
        if let Some((_, _, style)) = shown.iter_mut().find(|(action, ..)| action == "sign_in") {
            *style = "primary".into();
        }
    }
    shown
}

/// What to do before the pages: always for someone in no organization, and once for a new account that can do more than it
/// has. An invitation they may not have is no reason to ask.
pub fn asks_why(start: &Start, created: bool) -> bool {
    !start.has_organization || (created && start.ways.iter().any(|way| way.to != "join"))
}

/// The address to create an account at, which then goes on to the page that approves this app.
pub fn create_account_url(approve: &Url) -> Url {
    let mut url = approve.clone();
    if let Some(at) = approve.path().rfind("/nexus/") {
        let next = format!("{}?{}", &approve.path()[at..], approve.query().unwrap_or_default());
        url.set_path(&format!("{}/register", &approve.path()[..at]));
        url.query_pairs_mut().clear().append_pair("next", &next);
    }
    url
}

/// A typed address made whole, or what is wrong with it. The network layer checks it again.
pub fn typed_address(typed: &str) -> Result<String, &'static str> {
    let typed = typed.trim().trim_end_matches('/');
    let lower = typed.to_ascii_lowercase();
    if typed.is_empty() {
        return Err("Enter the address of your server.");
    }
    if let Some(rest) = lower.strip_prefix("http://") {
        let host = rest.split('/').next().unwrap_or(rest);
        let here = |name: &str| host.strip_prefix(name).is_some_and(|port| port.is_empty() || port.starts_with(':'));
        if !["localhost", "127.0.0.1", "[::1]"].into_iter().any(here) {
            return Err("This address is not encrypted. It must start with https://");
        }
    }
    Ok(if typed.contains("://") { typed.into() } else { format!("https://{typed}") })
}

/// An address as people write it. One that is not encrypted keeps its `http://`.
pub fn shown(address: &str) -> &str {
    let address = address.trim().trim_end_matches('/');
    address.strip_prefix("https://").unwrap_or(address)
}

/// A server id short enough to compare by eye.
pub fn short_id(id: &str) -> String {
    let letters: Vec<char> = id.chars().collect();
    if letters.len() <= 16 {
        return id.into();
    }
    format!("{}…{}", letters[..8].iter().collect::<String>(), letters[letters.len() - 4..].iter().collect::<String>())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn group(label: &str, pages: &[&str]) -> PageGroup {
        PageGroup { label: label.into(), pages: pages.iter().map(|p| PageLink { id: p.to_lowercase(), label: (*p).into() }).collect() }
    }

    fn labels(pages: &[PageLink]) -> Vec<&str> {
        pages.iter().map(|p| p.label.as_str()).collect()
    }

    #[test]
    fn the_bar_fills_from_the_page_list_and_leaves_out_what_is_not_there() {
        let long = pages(&[group("People", &["Leave", "Expenses"]), group("Work", &["Expenses", "Planner", "Wiki", "Mail"])]);
        assert_eq!(labels(slots(&long)), ["Leave", "Expenses", "Planner"], "each page once, in order");
        assert_eq!(labels(shortcuts(&long)), ["Leave", "Expenses", "Planner", "Wiki", "Mail"]);
        assert_eq!(labels(slots(&pages(&[group("People", &["Leave"])]))), ["Leave"]);
        assert!(slots(&pages(&[])).is_empty() && shortcuts(&pages(&[])).is_empty());
    }

    #[test]
    fn a_group_shows_only_pages_that_are_there() {
        let catalog: Catalog = serde_json::from_value(serde_json::json!({
            "etag": "1", "unavailable": [],
            "groups": [{ "id": "a", "label": "A", "pages": ["one", "gone"] }, { "id": "b", "label": "B", "pages": ["gone"] }],
            "pages": [{ "id": "one", "title": { "key": "k", "default": "One" }, "route": "/one", "revision": "1" }],
        }))
        .unwrap();
        assert_eq!(groups(&catalog), [PageGroup { label: "A".into(), pages: vec![PageLink { id: "one".into(), label: "One".into() }] }]);
    }

    #[test]
    fn finding_looks_at_pages_and_their_groups() {
        let all = [group("People", &["Leave", "Payslips"]), group("Work", &["Planner"])];
        assert_eq!(find(&all, " pLa "), [group("Work", &["Planner"])]);
        assert_eq!(find(&all, "people"), [group("People", &["Leave", "Payslips"])]);
        assert_eq!(find(&all, ""), all);
        assert!(find(&all, "zzz").is_empty());
    }

    #[test]
    fn each_state_has_its_screen() {
        let id = || "srv".to_string();
        assert_eq!(after_opening(&State::NoServer), "opening", "not reached: say so there");
        assert_eq!(after_opening(&State::Discovered { server_id: id() }), "sign-in", "no sign-in kept");
        assert_eq!(after_opening(&State::Locked { server_id: id() }), "sign-in");
        assert_eq!(after_opening(&State::Active { server_id: id() }), "shell");
    }

    #[test]
    fn back_never_skips_a_step_or_traps_anyone() {
        let first = |screen| back(screen, false, false, false);
        assert_eq!([first("server"), first("check"), first("sign-in"), first("code")], [Back::To("welcome"), Back::To("server"), Back::To("welcome"), Back::To("sign-in")]);
        let adding = |screen, locked| back(screen, false, true, locked);
        assert_eq!([adding("server", false), adding("sign-in", false), adding("sign-in", true)], [Back::Leave, Back::To("server"), Back::Leave]);
        assert_eq!([back("sign-in", true, false, false), back("opening", true, false, false)], [Back::Profiles, Back::Profiles]);
        assert_eq!([first("step"), first("join"), first("why")], [Back::To("why"), Back::To("why"), Back::Profiles]);
        assert_eq!([first("welcome"), first("named")], [Back::Nowhere, Back::Nowhere]);
    }

    #[test]
    fn only_buttons_that_work_are_offered() {
        let all = || [("sign_up", "primary"), ("sign_in", "plain"), ("change_server", "link")].map(|(a, s)| (a.to_string(), "x".to_string(), s.to_string())).to_vec();
        let seen = |locked, sign_up| offers(all(), locked, sign_up).into_iter().map(|(a, _, s)| format!("{a} {s}")).collect::<Vec<_>>();
        assert_eq!(seen(false, true), ["sign_up primary", "sign_in plain", "change_server link"]);
        assert_eq!(seen(false, false), ["sign_in primary", "change_server link"], "nobody can sign up there");
        assert_eq!(seen(true, false), ["sign_in primary"], "a build for one server has no way to another");
    }

    #[test]
    fn someone_new_is_asked_what_to_do_first_only_when_there_is_something_to_choose() {
        let start = |has_organization, choices: &[&str]| Start {
            has_organization,
            ways: choices.iter().map(|to| nexus_protocol::Way { id: to.to_string(), label: to.to_string(), words: String::new(), icon: String::new(), to: to.to_string() }).collect(),
            invitations: vec![],
        };
        assert!(asks_why(&start(false, &[]), false), "in no organization: there are no pages to show");
        assert!(asks_why(&start(true, &["join", "organization"]), true));
        assert!(!asks_why(&start(true, &["join"]), true));
        assert!(!asks_why(&start(true, &["join", "organization"]), false), "they only signed in");
    }

    #[test]
    fn creating_an_account_goes_on_to_approve_this_app() {
        let url = |u: &str| create_account_url(&Url::parse(u).unwrap()).to_string();
        assert_eq!(url("https://a.example/web/nexus/device?user_code=AB-CD"), "https://a.example/web/register?next=%2Fnexus%2Fdevice%3Fuser_code%3DAB-CD");
        assert_eq!(url("https://a.example/x/web/nexus/device?user_code=A"), "https://a.example/x/web/register?next=%2Fnexus%2Fdevice%3Fuser_code%3DA");
        assert_eq!(url("https://a.example/else?user_code=A"), "https://a.example/else?user_code=A", "not an address we know: leave it");
    }

    #[test]
    fn typed_addresses() {
        assert_eq!(typed_address(" aether.example.com/ ").unwrap(), "https://aether.example.com");
        assert_eq!(typed_address("https://a.example/x").unwrap(), "https://a.example/x");
        assert_eq!(typed_address("http://localhost:7900").unwrap(), "http://localhost:7900");
        for bad in ["", "  ", "http://a.example", "HTTP://a.example", "http://localhost.evil.example"] {
            assert!(typed_address(bad).is_err(), "{bad}");
        }
        assert_eq!(shown("https://a.example/"), "a.example");
        assert_eq!(shown("http://localhost:7900"), "http://localhost:7900");
    }

    #[test]
    fn short_names() {
        assert_eq!(["Kairaba Trading", "leave", "HR: pay slips", ""].map(initials), ["KT", "L", "HP", ""]);
        assert_eq!(short_id("srv_7k2mabcdefghq9xd"), "srv_7k2m…q9xd");
        assert_eq!(short_id("srv_1"), "srv_1");
    }
}
