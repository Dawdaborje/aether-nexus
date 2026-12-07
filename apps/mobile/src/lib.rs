//! MyAether for phones. The Android entry point; `main.rs` runs the same window on a desktop for development.

#[cfg(target_os = "android")]
#[no_mangle]
fn android_main(app: slint::android::AndroidApp) {
    slint::android::init(app.clone()).expect("slint android backend");
    let dir = app.internal_data_path().expect("app private dir");
    let store = std::sync::Arc::new(nexus_platform_android::secrets(dir.clone()).expect("secret store"));
    nexus_ui_common::run("android", store, dir).expect("ui");
}
