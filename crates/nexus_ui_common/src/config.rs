//! The settings file (`config.toml`), so a build can be pointed at a server without typing in the app. `build.rs` reads the
//! same format from `nexus.toml` and builds `[app]` and `[server]` into the app; a server in a file at run time wins over the
//! built-in one. Either is a suggestion: the person can still add any other server, unless the build said `change = false`.
//!
//! ```toml
//! [app]                                    # read at build time only
//! name = "Bakau Clinic"                    # optional: the app's name
//! id = "gm.bakauclinic.app"                # optional: keeps its files and sign-ins apart from MyAether's
//!
//! [server]
//! address = "https://aether.example.com"   # connect here at start, no typing
//! server_id = "srv_..."                    # optional: refuse this address if another server answers (NXS-SEC-02)
//! label = "Bakau Clinic"                   # optional: the name of the first profile on it
//! change = false                           # optional, read at build time only: this app has no other server
//!
//! [log]
//! level = "debug"                          # trace | debug | info | warn | error; NEXUS_LOG overrides it
//! ```
//!
//! A missing file is the default (the person types the address). An unreadable or mistaken file is an error that is shown
//! and logged, and the app then starts with defaults: it never guesses at a server. Unknown keys are errors, so a typo
//! such as `adress` is caught instead of silently ignored.

use std::path::Path;

use serde::Deserialize;

#[derive(Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Config {
    /// Built in by build.rs; here only so the file is not rejected.
    #[serde(default)]
    pub app: App,
    #[serde(default)]
    pub server: Server,
    #[serde(default)]
    pub log: Log,
    /// Read by build.rs at build time; here only so the file is not rejected.
    #[serde(default)]
    pub ui: Ui,
}

#[derive(Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct App {
    pub name: Option<String>,
    pub id: Option<String>,
}

#[allow(dead_code)] // only build.rs uses the names, only the app the rest
impl App {
    pub const NAME: &'static str = "MyAether";
    pub const ID: &'static str = "com.aether.myaether";
}

#[derive(Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Ui {
    pub setup_screen: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Server {
    pub address: Option<String>,
    pub server_id: Option<String>,
    pub label: Option<String>,
    /// `false`: the app is for this server only.
    pub change: Option<bool>,
}

impl Server {
    /// The server built into this app, if any.
    #[allow(dead_code)] // build.rs shares this file
    pub fn built_in() -> Self {
        let own = |v: Option<&str>| v.map(String::from);
        Self {
            address: own(option_env!("NEXUS_SERVER_ADDRESS")),
            server_id: own(option_env!("NEXUS_SERVER_ID")),
            label: own(option_env!("NEXUS_SERVER_LABEL")),
            change: option_env!("NEXUS_SERVER_CHANGE").map(|v| v != "no"),
        }
    }

    /// The server to use: this one from the file at run time, or the built-in one when the file names none or the build
    /// allows no other. Never a mix of the two.
    #[allow(dead_code)]
    pub fn or(self, built: Self) -> Self {
        if self.address.is_none() || built.change == Some(false) { built } else { Self { change: None, ..self } }
    }
}

#[derive(Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Log {
    pub level: Option<String>,
}

pub fn parse(text: &str) -> Result<Config, String> {
    let config: Config = toml::from_str(text).map_err(|e| e.to_string())?;
    if let Some(a) = config.server.address.as_deref() {
        if a.trim().is_empty() {
            return Err("server.address is empty".into());
        }
    } else if config.server.server_id.is_some() || config.server.label.is_some() {
        return Err("server.address is missing".into());
    }
    if config.server.label.as_deref().is_some_and(|l| l.trim().is_empty() || l.chars().any(char::is_control)) {
        return Err("server.label is empty, or has a line break".into());
    }
    if config.app.name.as_deref().is_some_and(|n| n.trim().is_empty() || n.chars().count() > 30 || n.chars().any(char::is_control)) {
        return Err("app.name is empty, longer than 30 characters, or has a line break".into());
    }
    let part = |p: &str| p.starts_with(|c: char| c.is_ascii_lowercase()) && p.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_');
    if config.app.id.as_deref().is_some_and(|i| !i.contains('.') || !i.split('.').all(part)) {
        return Err("app.id must look like gm.example.app: lower-case letters, digits and _, with dots between".into());
    }
    if let Some(l) = config.log.level.as_deref() {
        l.parse::<log::LevelFilter>().map_err(|_| format!("log.level {l:?} is not a log level"))?;
    }
    Ok(config)
}

/// `Ok(None)` when there is no file; `Err` with a message fit to show when there is one and it is wrong.
pub fn load(path: &Path) -> Result<Option<Config>, String> {
    match std::fs::read_to_string(path) {
        Ok(text) => parse(&text).map(Some).map_err(|e| format!("{}: {e}", path.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("{}: {e}", path.display())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_documented_file() {
        let c = parse("[server]\naddress = \"https://a.example\"\nserver_id = \"srv_1\"\n[log]\nlevel = \"debug\"\n").unwrap();
        assert_eq!(c.server.address.as_deref(), Some("https://a.example"));
        assert_eq!(c.server.server_id.as_deref(), Some("srv_1"));
        assert_eq!(parse("").unwrap(), Config::default());
    }

    #[test]
    fn mistakes_are_errors_not_guesses() {
        assert!(parse("[server]\nadress = \"x\"\n").is_err(), "typo");
        assert!(parse("[server]\naddress = \"  \"\n").is_err(), "blank");
        assert!(parse("[server]\nserver_id = \"s\"\n").is_err(), "an id of no server");
        assert!(parse("[log]\nlevel = \"loud\"\n").is_err(), "bad level");
        assert!(parse("[server\n").is_err(), "not toml");
        assert!(parse("[app]\nid = \"../clinic\"\n").is_err(), "an id is also a folder name");
        assert!(parse("[app]\nid = \"gm.clinic.app\"\nname = \"Clinic\"\n").is_ok());
        assert!(parse("[app]\nname = \" \"\n").is_err(), "no name");
        assert_eq!(load(Path::new("/nonexistent/nexus.toml")), Ok(None));
    }

    #[test]
    fn a_file_wins_over_the_built_in_server_and_they_never_mix() {
        let of = |address: Option<&str>, id: Option<&str>| Server { address: address.map(Into::into), server_id: id.map(Into::into), label: None, change: None };
        let built = of(Some("https://built"), Some("srv_built"));
        assert_eq!(of(None, None).or(built.clone()), built);
        assert_eq!(of(Some("https://file"), None).or(built), of(Some("https://file"), None), "not the other server's id");
        let locked = Server { change: Some(false), ..of(Some("https://built"), None) };
        assert_eq!(of(Some("https://file"), None).or(locked.clone()), locked, "a build for one server has no other");
    }
}
