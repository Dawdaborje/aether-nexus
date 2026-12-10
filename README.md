<p align="center">
  <img src="./assets/logo.svg" alt="MyAether" width="96">
</p>

<h1 align="center">MyAether</h1>

<p align="center">
  <strong>The native client app for <a href="https://github.com/Dawdaborje/aether">Aether</a>, written in Rust with Slint.</strong><br>
  Aether is the server. MyAether is how you use it from your phone.
</p>

---

## Status

Early development. Today the app can:

- connect to an Aether server, by typed address or from a config file
- sign in with a device code that you approve in any browser
- list the pages you have access to
- open list pages, showing two columns per row

Other page types ask you to update the app. Android is the only packaged target; the desktop window is for development, and forgets your sign-in when closed.

## Getting started

You need Rust, [`just`](https://github.com/casey/just) and an Aether server that serves the `/api/nexus/v1/` API.

```sh
cp nexus.example.toml nexus.toml   # set your server address
just run                           # open the app in a desktop window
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

## Layout

| Path | What it holds |
|---|---|
| `apps/mobile` | The app's entry points |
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

Design documents are in [`docs/`](docs/README.md). They describe where the project is going, so not all of it is built yet.

## License

MIT, see [LICENSE](LICENSE). The UI uses [Slint](https://slint.dev) under the Slint Royalty-free License 2.0, which requires the Slint credit the app shows.
