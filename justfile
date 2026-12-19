# Android toolchain locations (override with env vars if yours differ).
export ANDROID_HOME := env("ANDROID_HOME", home_directory() / "Android/Sdk")
export ANDROID_NDK_ROOT := env("ANDROID_NDK_ROOT", ANDROID_HOME / "ndk/30.0.14904198")
export ANDROID_NDK_HOME := ANDROID_NDK_ROOT

apk := "target/debug/apk/MyAether.apk"

default:
    @just --list

# All workspace tests (no network needed once crates are cached).
test:
    cargo test --workspace --offline

# Lint-level check of everything, including the Android-only secret store.
check:
    cargo check --workspace --offline
    cargo check -p nexus_platform_android --target aarch64-linux-android --offline

# The desktop app (sign-ins in the system keychain).
desktop:
    cargo run -p aether_nexus_desktop

# The phone app in a window on this desktop (secrets in memory; development only).
run:
    cargo run -p aether_nexus_mobile

# Debug APK at target/debug/apk/MyAether.apk.
apk:
    cd apps/mobile && cargo apk build --lib

# Release APK (smaller; signed with the debug key until a release key exists).
apk-release:
    cd apps/mobile && cargo apk build --lib --release

# Install on the attached phone (USB debugging on).
install: apk
    adb install -r {{apk}}

# Install, start, and follow the app's log.
launch: install
    adb shell am start -n com.aether.myaether/android.app.NativeActivity
    adb logcat -s RustStdoutStderr:V

# Put nexus.toml on the phone, where the app reads its config (start the app once first so the folder exists).
push-config:
    adb shell mkdir -p /sdcard/Android/data/com.aether.myaether/files
    adb push nexus.toml /sdcard/Android/data/com.aether.myaether/files/config.toml
