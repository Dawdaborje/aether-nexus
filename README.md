<p align="center">
  <img src="./assets/logo.svg" alt="MyAether" width="96">
</p>

<h1 align="center">MyAether</h1>

<p align="center">
  <strong>The native client app for <a href="https://github.com/Dawdaborje/aether">Aether</a>, written in Rust with Slint.</strong><br>
  Aether is the server. MyAether is how you use it from your phone or your desktop.
</p>

---

## Status

Early development. Today the app can:

- connect to an Aether server: the one built in, one from a config file, or a typed address
- open on a welcome screen that a custom build can change (look, words and buttons)
- sign in through your browser, or with a code on another device; the app never sees your password
- show you who a typed server is before you use it
- keep several profiles (accounts and servers), switch between them, rename them and sign out of one without touching the others
- show the pages you have access to: a bar and a menu on a phone, a sidebar on a wide window, and a search
- let a new person sign up, where the server allows it, and answer the setup questions its plugins ask
- open list pages, showing two columns per row

Other page types ask you to update the app. Android is the only packaged target. The desktop app runs from source and keeps sign-ins in the system keychain (on Linux it needs the `dbus` library and a Secret Service such as GNOME Keyring or KWallet).

## Getting started

You need Rust, [`just`](https://github.com/casey/just) and an Aether server that serves the `/api/nexus/v1/` API.

```sh
cp nexus.example.toml nexus.toml   # set your server address
just desktop                       # open the desktop app
just run                           # or the phone app in a window, which forgets sign-ins (development)
just test                          # run all tests
```

Cargo runs offline in `just test` and `just check`, so run `cargo fetch` once first.

### Android

You also need the Android SDK and NDK, `cargo-apk` and the Rust target:

```sh
cargo install cargo-apk
rustup target add aarch64-linux-android
```

With a phone connected and USB debugging on:

```sh
just launch        # build, install, start and follow the log
just push-config   # copy nexus.toml to the phone (start the app once first)
```

`just apk` only builds `target/debug/apk/MyAether.apk`. If your SDK or NDK live elsewhere, set `ANDROID_HOME` and `ANDROID_NDK_ROOT`.

### Your own app

`nexus.toml` and a folder with `setup.xml` make a build your own: name, server, colours, words and buttons. The rules are in
[First run and sign-up](docs/design/first-run-and-sign-up.md#6-custom-builds). For Android, also set `package` and `label` in
`apps/mobile/Cargo.toml`; the build stops if they do not match.

## Layout

| Path | What it holds |
|---|---|
| `apps/mobile` | The phone app |
| `apps/desktop` | The desktop app, with the system keychain |
| `setup_screen` | The welcome screen's look, words and buttons |
| `crates/nexus_ui_common` | Slint screens, config and logging |
| `crates/nexus_engine` | App state and flows, no UI |
| `crates/nexus_client` | HTTP calls to the server |
| `crates/nexus_auth` | Sign-in, tokens and device keys |
| `crates/nexus_cache` | Offline cache |
| `crates/nexus_protocol` | Request and response types |
| `crates/nexus_page_schema` | Page definitions and validation |
| `crates/nexus_platform` | Interfaces to the operating system |
| `crates/nexus_platform_android` | Android secret storage |
| `crates/nexus_testkit` | Fake server and test doubles |

*Nexus* is the project's code name; *MyAether* is the app people see.

## Documentation

Design documents are in [`docs/`](docs/README.md). They describe where the project is going, so not all of it is built yet. The [roadmap](docs/roadmap.md) says what is built and what comes next.

## License

MIT, see [LICENSE](LICENSE). The UI uses [Slint](https://slint.dev) under the Slint Royalty-free License 2.0, which requires the Slint credit the app shows.
