//! Development run on a desktop (`cargo run -p aether_nexus_mobile`). Not a shipped target: secrets are kept in memory.

#[cfg(not(target_os = "android"))]
fn main() {
    let store = std::sync::Arc::new(nexus_testkit::MemorySecrets::default());
    let dir = std::env::temp_dir().join("myaether-dev");
    std::fs::create_dir_all(&dir).expect("dev dir");
    nexus_ui_common::run("android", store, dir).expect("ui");
}

#[cfg(target_os = "android")]
fn main() {}
