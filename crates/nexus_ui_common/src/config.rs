//! The settings file (`config.toml`), so a build can be pointed at a server without typing in the app.
//!
//! ```toml
//! [server]
//! address = "https://aether.example.com"   # connect here at start, no typing
//! server_id = "srv_..."                    # optional: refuse to talk to any other server (NXS-SEC-02)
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
pub struct Ui {
    pub setup_screen: Option<String>,
}

#[derive(Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Server {
    pub address: Option<String>,
    pub server_id: Option<String>,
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
        assert!(parse("[log]\nlevel = \"loud\"\n").is_err(), "bad level");
        assert!(parse("[server\n").is_err(), "not toml");
        assert_eq!(load(Path::new("/nonexistent/nexus.toml")), Ok(None));
    }
}
