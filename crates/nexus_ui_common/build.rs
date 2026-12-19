//! Compiles the Slint UI, first turning `setup.xml` (the welcome screen, see `src/setup.rs`) into `setup-config.slint`.
//! The folder comes from `[ui] setup_screen` in `$NEXUS_CONFIG` / `nexus.toml` / `nexus.example.toml`
//! (relative to that file), so it is fixed at build time. `[app]` and `[server]` of the first two are built in; the
//! example's server is not a real one, so it is left out.
use std::path::{Path, PathBuf};
use std::{env, fs};

#[path = "src/config.rs"]
mod config;
#[path = "src/setup.rs"]
mod setup;

/// Where cargo-apk takes the phone app's name and id from.
const ANDROID_MANIFEST: &str = "../../apps/mobile/Cargo.toml";

fn main() {
    let root = Path::new("../..");
    let config = env::var_os("NEXUS_CONFIG").map(PathBuf::from).into_iter()
        .chain([root.join("nexus.toml"), root.join("nexus.example.toml")])
        .find(|p| p.exists());
    println!("cargo:rerun-if-env-changed=NEXUS_CONFIG");
    for file in ["../../nexus.toml", "../../nexus.example.toml", "ui", ANDROID_MANIFEST] {
        println!("cargo:rerun-if-changed={file}");
    }

    let mut dir = root.join("setup_screen");
    let mut app = config::App::default();
    if let Some(cfg) = config {
        println!("cargo:rerun-if-changed={}", cfg.display());
        let settings = config::load(&cfg).unwrap_or_else(|e| panic!("{e}")).expect("it exists");
        if let Some(p) = settings.ui.setup_screen {
            dir = cfg.parent().unwrap().join(p);
        }
        if cfg.file_name().is_none_or(|n| n != "nexus.example.toml") {
            build_in(settings.server).unwrap_or_else(|e| panic!("{}: {e}", cfg.display()));
            app = settings.app;
        }
    }
    if env::var("CARGO_CFG_TARGET_OS").is_ok_and(|os| os == "android") {
        same_on_android(&app).unwrap_or_else(|e| panic!("{e}"));
    }
    let name = app.name.as_deref().unwrap_or(config::App::NAME);
    println!("cargo:rustc-env=NEXUS_APP_NAME={name}");
    println!("cargo:rustc-env=NEXUS_APP_ID={}", app.id.as_deref().unwrap_or(config::App::ID));

    let file = dir.join("setup.xml");
    println!("cargo:rerun-if-changed={}", file.display());
    let text = fs::read_to_string(&file).unwrap_or_else(|e| panic!("{}: {e}", file.display()));
    let logo = root.join("assets/logo.svg").canonicalize().expect("assets/logo.svg");
    let made = setup::generate(&text, &dir, &logo, name).unwrap_or_else(|e| panic!("{}:{e}", file.display()));
    for image in made.images {
        println!("cargo:rerun-if-changed={}", image.display());
    }
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    fs::write(out.join("setup-config.slint"), made.slint).unwrap();

    slint_build::compile_with_config("ui/main.slint", slint_build::CompilerConfiguration::new().with_include_paths(vec![out]))
        .expect("slint compile");
}

/// Hand the server to the app's code (`config::Server::built_in`).
fn build_in(server: config::Server) -> Result<(), String> {
    let locked = server.change == Some(false);
    if locked && server.address.is_none() {
        return Err("[server] change = false needs an address".into());
    }
    println!("cargo:rustc-env=NEXUS_SERVER_CHANGE={}", if locked { "no" } else { "yes" });
    for (name, value) in [("ADDRESS", server.address), ("ID", server.server_id), ("LABEL", server.label)] {
        let Some(value) = value else { continue };
        let value = value.trim();
        if value.chars().any(char::is_control) {
            return Err(format!("[server] {value:?} has a line break"));
        }
        if name == "ADDRESS" && !value.starts_with("https://") && !value.starts_with("http://") {
            return Err(format!("[server] address must start with https://, got {value:?}"));
        }
        println!("cargo:rustc-env=NEXUS_SERVER_{name}={value}");
    }
    Ok(())
}

/// The phone takes its name and id from `apps/mobile/Cargo.toml`, not from here, so a custom build that forgot one of them
/// would pass for the official app. Stop instead.
fn same_on_android(app: &config::App) -> Result<(), String> {
    let text = fs::read_to_string(ANDROID_MANIFEST).map_err(|e| format!("{ANDROID_MANIFEST}: {e}"))?;
    let manifest: toml::Table = toml::from_str(&text).map_err(|e| format!("{ANDROID_MANIFEST}: {e}"))?;
    let android = manifest.get("package").and_then(|p| p.get("metadata")).and_then(|m| m.get("android"));
    let label = android.and_then(|a| a.get("application")).and_then(|a| a.get("label"));
    for (key, want, has) in [("package", &app.id, android.and_then(|a| a.get("package"))), ("label", &app.name, label)] {
        let Some(want) = want else { continue };
        if has.and_then(|v| v.as_str()) != Some(want) {
            return Err(format!("set {key} = {want:?} for Android in apps/mobile/Cargo.toml, to match [app] in nexus.toml"));
        }
    }
    Ok(())
}
