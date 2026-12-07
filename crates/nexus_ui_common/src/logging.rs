//! The one logger (D10: local only, no telemetry). Lines go to stderr, which Android forwards to logcat under the tag
//! `RustStdoutStderr` (`adb logcat -s RustStdoutStderr`). Our own crates log at debug in a debug build and at info otherwise;
//! `NEXUS_LOG=trace|debug|info|warn|error` overrides that. Everything else (slint, reqwest, ...) is held to warnings.
//!
//! Nothing here redacts: the crates never put a token, key, query string, header or request body into a message, and the
//! test below keeps the formatting honest. Add redaction and a size-bounded file (section 8) before logs can be exported.
//! shortcut: stderr only, no file and no export, until the diagnostics screen exists.

use std::io::Write;
use std::time::{SystemTime, UNIX_EPOCH};

use log::{LevelFilter, Log, Metadata, Record};

struct Logger(LevelFilter);

fn ours(target: &str) -> bool {
    target.starts_with("nexus_") || target.starts_with("aether_nexus")
}

impl Log for Logger {
    fn enabled(&self, m: &Metadata) -> bool {
        m.level() <= if ours(m.target()) { self.0 } else { LevelFilter::Warn }
    }

    fn log(&self, r: &Record) {
        if self.enabled(r.metadata()) {
            let _ = writeln!(std::io::stderr(), "{}", line(r.level(), r.target(), &r.args().to_string(), now()));
        }
    }

    fn flush(&self) {}
}

fn now() -> u128 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis())
}

/// `1700000000.123 INFO  nexus_engine: message`
fn line(level: log::Level, target: &str, message: &str, millis: u128) -> String {
    // One line per record: a newline inside a message could forge a second record.
    let message = message.replace(['\n', '\r'], " ");
    format!("{}.{:03} {level:<5} {target}: {message}", millis / 1000, millis % 1000)
}

/// `NEXUS_LOG`, then the config file's level, then the build's default.
fn level(from_config: Option<&str>) -> LevelFilter {
    std::env::var("NEXUS_LOG")
        .ok()
        .and_then(|v| v.parse().ok())
        .or_else(|| from_config?.parse().ok())
        .unwrap_or(if cfg!(debug_assertions) { LevelFilter::Debug } else { LevelFilter::Info })
}

/// Safe to call twice (a second call is ignored).
pub fn init(from_config: Option<&str>) {
    let level = level(from_config);
    if log::set_boxed_logger(Box::new(Logger(level))).is_ok() {
        log::set_max_level(LevelFilter::Trace); // the logger filters; our crates and the rest differ
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_line_per_record_and_only_our_crates_are_chatty() {
        let l = line(log::Level::Info, "nexus_engine", "a\nb\r\nc", 1_700_000_000_123);
        assert_eq!(l, "1700000000.123 INFO  nexus_engine: a b  c");
        let logger = Logger(LevelFilter::Debug);
        let at = |target: &str, level| logger.enabled(&Metadata::builder().target(target).level(level).build());
        assert!(at("nexus_client::http", log::Level::Debug));
        assert!(!at("reqwest::connect", log::Level::Debug));
        assert!(at("reqwest::connect", log::Level::Warn));
    }
}
