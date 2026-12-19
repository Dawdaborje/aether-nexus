---
title: "Aether Nexus desktop and mobile clients"
status: partly built
---

# Aether Nexus desktop and mobile clients

**Status: partly built** (see the [roadmap](../roadmap.md)). Aether Nexus provides native desktop and mobile clients for an Aether server. Both clients are Rust applications using Slint for their UI and are shipped as separate application binaries. They may share Rust crates for protocol, cache, authentication, widget definitions, and domain logic. Aether plugins declare which pages are available to each client. The server remains responsible for routing plugin API calls and enforcing authorization.

This proposal covers the Nexus client architecture and the corresponding Aether server work. It builds on Aether's existing XML plugin pages, plugin capabilities, API, and compiled page views; the server exposes a native-client page catalog under `/api/nexus/v1/`.

## Naming

**MyAether** is the product name people see, on every platform. **Nexus** is the internal code name of the project.

| Where | Name |
|---|---|
| App name in stores, launchers, window titles, home screens, About screen | **MyAether** (one word, capital M and A), on Android, iOS, Linux, Windows and macOS alike. No per-platform name such as "MyAether Desktop" or "MyAether Mobile"; the store already tells people which build they get. |
| Desktop executable and Linux command | `myaether` (`myaether.exe` on Windows, `MyAether.app` on macOS) |
| Cargo packages | `aether_nexus_desktop` and `aether_nexus_mobile`, each with `[[bin]] name = "myaether"` |
| Repository, crates, docs | `nexus`, `nexus_*`, "Aether Nexus" in document titles |
| Server API and requirement ids | `/api/nexus/v1/`, `X-Nexus-*` headers, `[nexus]` manifest section, `nexus_pages/`, `NXS-SEC-nn`. These are contracts and keep the code name, so a future product rename never changes the protocol. |
| Text written for people (errors, update prompts, the device list in the web profile, sign-in notifications) | MyAether, for example "Update MyAether to open this page" |

Bundle and application ids (Android package, iOS bundle id, macOS bundle id, Windows AppUserModelID, Linux app id) are reverse-domain ids under the project's domain ending in `.myaether`. Choose the domain before the first store upload; an id cannot change after release.

## Goals

- Ship independent desktop and mobile binaries, each with a Slint-native shell and navigation model.
- Reuse protocol and non-UI code without requiring one binary or one responsive UI for every device.
- Let a plugin or workspace identify pages intended for desktop, mobile, or both.
- Let a client load and cache the page catalog and permitted page data for offline viewing.
- Route page actions through the existing Aether API and capability model.
- Keep plugins declarative: plugin page files describe supported views and their data/action bindings; they do not ship executable client code.

## Non-goals for the first release

- Running plugin code on the client.
- Offline writes, queued mutations, or conflict resolution.
- Guaranteeing that every web page can be rendered by a native client. A page must use the supported Nexus page schema and component set.
- Making a capability declaration in client metadata an authorization grant.
- Replacing Aether's web application or its existing `pages/` directory.

## Application and crate layout

The Rust workspace should build two application targets, `aether_nexus_desktop` and `aether_nexus_mobile`, both shipped to people as MyAether (see Naming). They remain separately installable and launchable. Shared code belongs in workspace crates, not in a combined app binary.

Suggested crate boundaries (names are illustrative):

| Crate | Responsibility |
|---|---|
| `nexus_protocol` | Versioned request/response types for discovery, page catalogs, API calls, and errors. No UI dependencies. |
| `nexus_auth` | Session/token handling and secure credential storage adapters. |
| `nexus_cache` | Catalog and response cache, freshness metadata, and cache invalidation. |
| `nexus_page_schema` | Validated, versioned page definition types and compatibility checks. |
| `nexus_ui_common` | Reusable presentation helpers, shared widget definitions, and Slint components where they are genuinely common. |
| Rust desktop app | Desktop shell, Slint UI, windowing, navigation, and desktop-specific interaction. |
| Rust mobile app | Mobile shell, Slint UI, navigation, lifecycle, and mobile-specific interaction. |

The two app targets can use different Slint layouts and feature sets. Platform-specific storage, keychain, notifications, and lifecycle integrations should be behind small interfaces selected by each binary.

## Plugin page declarations

Existing Aether plugins place web page XML under `pages/`. Nexus needs an explicit native-client contract. The proposed convention is:

```text
<plugin>/
├── pages/                 # Existing Aether web pages; unchanged
└── nexus_pages/           # Optional Nexus page XML, adaptive to window size
```

`nexus_pages/` is optional. Simple web list and form pages are **derived** into Nexus pages by the server, so a plugin works in MyAether without any `nexus_pages/`; a `nexus_pages/` file with the same `id` overrides a derived page, and pages the server cannot derive are listed as web only. See [Architecture](architecture.md) section 5.1a. Pages adapt to the window's size class (`compact`, `medium`, `expanded`) with one file, and carry an optional `targets` attribute (`desktop`, `mobile`; default both). A phone, a tablet and a narrow desktop window are classes of the same page, not separate directories; see [Responsive pages and themes](responsive-and-themes.md). A plugin that needs a different page per binary writes two files with the same `id` and different `targets`. A workspace packages plugins; it should not silently make every member page available. The owning plugin is the source of each page's identity, route, required capability, and bindings. A workspace may later define an explicit policy to include/exclude plugin pages, but must not override permissions.

Each file describes one page in a constrained Nexus XML schema. Example (illustrative, not a committed schema):

```xml
<nexus-page schema="1" id="contracts.list" title="Contracts"
            route="/contracts">
  <data id="rows" kind="record" model="contract" fields="number,customer" page_size="50"/>
  <layout kind="list" data="rows">
    <column field="number" label="Number"/>
    <column field="customer" label="Customer"/>
  </layout>
</nexus-page>
```

Here `route` is a Nexus client route. A data source is either a `record` source (a model the plugin offers in its `[[api]]` blocks, read through the existing record API rules) or an `operation` source (a plugin function the plugin lists as callable by Nexus, for example `contracts/list_contracts`). `record` is the default; `operation` is the escape hatch for what the record API cannot express. Plugin page XML does not contain an `/api/plugins/...` URL. Nexus addresses data and actions by **page id and source/action id** and the Aether backend resolves them against the plugin that owns the compiled page, dispatching through the existing plugin invocation path. See [Architecture](architecture.md) sections 5 and 7.

Plugins also declare the minimum Nexus client version they support in `plugin.toml`. “Client version” means the MyAether desktop or mobile application version, not the Aether server version. The proposed manifest shape is:

```toml
[nexus]
min_client_version = "1.4.0"

# Optional overrides when a plugin uses a feature supported by only one target version.
[nexus.min_client_versions]
desktop = "1.4.0"
mobile = "1.6.0"
```

The global value is the fallback for both clients; target-specific values override it. Versions use SemVer. Aether validates the values when loading the plugin and includes the effective minimum in the authenticated page catalog. Before showing a page, Nexus compares its own version for that target. If it is too old, it explains that the client needs an update and hides or disables the incompatible page. The server also rejects an incompatible client request with a structured `client_version_unsupported` response, so an older or modified client cannot bypass the manifest requirement. Plugins with no `[nexus]` section remain loadable and are treated as having no declared minimum.

The schema keeps the page's client route/deep link separate from its plugin operation binding. Bindings use a strict plugin-relative path such as `contracts/list_contracts`, plus typed inputs and an expected response shape; they are never arbitrary HTTP routes. The owning plugin is determined from the compiled page/catalog entry, so a page cannot call another plugin by changing its path. Aether validates the path against that plugin's declared callable functions when loading the package and again resolves it through normal authorization at request time. Unknown, malformed, traversal-like, or undeclared operation paths fail validation or dispatch closed.

The schema should support, at minimum:

- Stable page ID, title, optional icon, ordering, and client target (the optional `targets` attribute, default both).
- A page route/deep link within the Nexus client.
- A finite set of built-in layout/component types and their typed data bindings.
- Read sources and action bindings, each mapped to a backend operation and the capability needed by that operation.
- Optional offline policy for read data: `none` or `cache`; default should be `none` until a page opts in.
- Schema version and compatibility metadata. The plugin manifest carries the minimum client version; page-level metadata may require a newer version only when a specific page needs a newer component than the rest of the plugin.
- An explicit list of required widget IDs, checked against the target client's advertised widget catalog.

## Widget compatibility contract

Each client binary publishes a versioned supported-widget catalog as part of client discovery. The catalog is explicit for every target; a widget is not assumed available merely because Slint can draw a similar control. Widget IDs and input/output behavior are stable schema contracts, while each client maps them to a native Slint implementation appropriate for its platform.

The initial common widget catalog should be intentionally small and include layout primitives such as `row`, `rows`, `column`, `columns`, `spacer`, and `scroll`; content widgets such as `text`, `icon`, and `image`; interaction widgets such as `button`, `text_input`, `search_input`, `checkbox`, and `selection`; and data widgets such as `list`, `record_detail`, `form`, and `empty_state`. The exact IDs, properties, accessibility behavior, and data binding rules must be specified in the schema and fixture corpus before implementation. Desktop and mobile may add target-specific widgets, but page definitions must declare the widget IDs they require.

For example, a compiled page can carry `requires_widgets: ["column", "row", "list"]`. Aether validates those IDs against the declared Nexus widget schema when compiling. At discovery, Nexus compares a page's required widget IDs with the widget catalog supported by that binary and its version. Unsupported pages are omitted from normal navigation with an explanation in a compatibility/details view; they must not crash the shell or be rendered as arbitrary unknown XML. If the plugin's declared minimum client version is newer than the installed client, that requirement takes precedence and the page is marked as requiring an update.

Widget support is distinct from an operating system capability (camera, file picker, notifications). Camera, code scanning, file picking and location are a closed set of `device` actions that a plugin declares in `[nexus] device` and that only fill a declared input; see [Architecture](architecture.md) section 5.6. Neither widget support nor platform capability declarations authorize backend API access.

The page declaration is a UI contract and navigation hint. The capability field tells the client which action to hide or disable when the session lacks a grant; it never substitutes for the server checking the caller, organization, plugin installation, function exposure, and capability on every request.

## Compile and publish lifecycle in Aether

On plugin load, Aether should discover the `nexus_pages/` directory when present, parse and validate their XML, and compile them into versioned JSON artifacts alongside the existing compiled page views. Compilation should happen once per immutable plugin revision, not on every API request. The compiled representation should be stored in the plugin catalog/revision and/or the existing `app_dir/views/<plugin>/<version>/` area, with deterministic output and a schema version.

If a native page file is malformed, references an unavailable function/capability, uses an unsupported component, or duplicates an ID/route within its target, loading that plugin revision should fail validation with file and line context. `--dry-run` and plugin validation should report the same diagnostics without persisting the revision. A plugin with no Nexus page directories remains valid and behaves as it does today.

The server should expose a versioned authenticated discovery endpoint that returns only pages available to the current organization and user. It should filter by installed plugin version, declared client target, page visibility/roles, and current authorization. The client should not download all plugin definitions and decide access by itself. Catalog responses should include stable IDs, schema/client compatibility, artifact revision or ETag, and the permitted page definitions.

The XML-to-JSON compiler output is a data format contract shared by Aether and Nexus. The schema crate may be shared in the Rust workspace only if repository ownership and dependency boundaries allow it; otherwise, keep the schema specification and fixtures in Nexus and require Aether's compiler to emit the same versioned contract.

## Online and offline behavior

“Appear offline” means the app can open its shell and previously cached, explicitly cacheable views without a live connection. It does not imply that the app can make authorized calls while disconnected.

When online, the client authenticates, fetches its page catalog, and retrieves data through Aether. A page marked cacheable may save a bounded snapshot with a server-issued validator (ETag or opaque revision), fetch time, user and organization scope, and expiry metadata. When offline, the client may show that snapshot with a clear offline/staleness indicator. Pages without an approved cache policy show an unavailable state.

On reconnect, sync is **pull-based revalidation** for the first release:

1. Re-authenticate and confirm the active account, server, and organization before accessing cached data.
2. Fetch the current authorized page catalog and compare its catalog validator, plugin revision, and minimum client versions with the cached catalog. Remove cached pages no longer present or accessible.
3. For each open or cached page opted into offline reads, send the last server-issued data validator with the read request (for example `If-None-Match`). The server either returns `not_modified` or a new authorized snapshot and validator. A client-provided validator is only a cache optimization; the server still authenticates and authorizes the read.
4. Replace cached snapshots atomically only after a successful response. On authentication expiry, authorization failure, or organization change, lock or clear cached content according to the user's local-data policy.
5. Mark the view current only after revalidation succeeds. If a request fails due to network/server error, keep eligible cached data visibly stale and retry with bounded backoff.

The client detects stale data through server-issued validators rather than guessing from local timestamps: a changed ETag/revision means the snapshot changed, while `not_modified` confirms it is unchanged at validation time. Apply a bounded max age when the server cannot be reached; after expiry, label the snapshot expired and optionally require an online refresh before opening sensitive content. A server push/invalidation channel may later reduce detection latency, but reconnect validation remains authoritative.

Offline writes are excluded from the first release, so there is no offline mutation queue or merge behavior. A later write-sync design must specify idempotency keys, durable pending-operation records, per-operation authorization at replay time, conflict detection, and user-visible resolution. If server state changed while the client was offline, the client must not silently overwrite it.

For the initial release:

- Cache reads only when the page explicitly opts in and its payload is safe for local storage. Cached data is always encrypted at rest (there is no unencrypted cache mode), and a page declares a `max_age` and a `sensitivity`; see [Security](security.md) section 10.
- Store structured cache entries and validators in SQLite; keep credentials/keys in OS-protected storage and large offline files in the app-private file store.
- Scope every cache entry to server, account, organization, plugin, and page; clear or make inaccessible on sign-out/account switch and organization switch.
- Use OS-provided encrypted storage where available. Do not cache credentials in page data or logs.
- Disable mutations while offline. Do not optimistically claim that an action succeeded.
- On reconnect, revalidate the catalog and cached data before presenting them as current.
- Compare server-issued catalog/data validators on reconnect. Network errors leave cache visibly stale; validation failures lock or remove it according to the local-data policy.
- Support cache size/expiry limits and a user-visible “clear offline data” action.
- Treat server revocation as effective on the next online authorization check; explain that already downloaded snapshots cannot be remotely erased while a device is offline.

Offline cache is local device data, not a second source of truth. This proposal does not promise offline availability for every plugin or every record.

## Local persistence

SQLite is the structured store for offline client state. Each app target can use the same logical schema through a shared `nexus_cache` Rust crate while choosing its platform-specific database location and key protection. SQLite stores only information needed to restore eligible views and revalidate them, such as scoped page catalog entries, page snapshots, server validators, timestamps/expiry, and cache metadata. It is not a general mirror of the Aether database.

Every row is scoped by server identity, account identity, organization identity, plugin and page (and where relevant record/query parameters). Sign-out, account changes, server removal, and organization changes must invalidate or isolate that scope. The cache needs schema migrations, transactional snapshot replacement, size/age eviction, and a user-visible clear action. Sensitive cached payloads require an explicit page cache opt-in and an at-rest protection strategy appropriate to each platform; use encrypted SQLite where available/required, with encryption keys held in OS-protected key storage rather than stored beside the database. If a platform cannot protect a payload to the app's security policy, do not persist that payload.

Use other platform storage for data that should not live in the structured cache: OS keychain/credential vault for refresh tokens and database encryption keys; secure preferences for small installation settings; and an app-private file store for large offline attachments or media, indexed from SQLite with size, scope, and expiry metadata. Do not put credentials or large binary objects in ordinary SQLite columns by default. Temporary downloads should be removed after import or expiry. The precise encryption/database library is a platform implementation decision, but it must preserve the same scope, expiry, and clear-data guarantees on both targets.

## Security and API boundaries

The full threat model and numbered requirements are in [Security](security.md); the structure is in [Architecture](architecture.md). This section is the summary.

- **Authentication does not exist for native clients yet.** Aether's credentials today are the browser cookie and `aet_` API tokens, which are accepted only on `/api/plugins/...` and `/api/v1/...`. Nexus needs a native login (authorization code with PKCE or device code, short-lived access tokens, a rotating device-bound refresh token, a device registry with per-device revocation) that ends in the same session policy point as other sign-in paths, so multi-factor applies. This is Aether work and a blocker for everything else.
- Every request is authenticated by Aether using its supported session mechanism. Nexus must not invent a parallel authorization protocol.
- The server checks authorization for each request, including capability grants and organization scoping. Client-side hiding is only presentation behavior.
- A page declaration binds to a strict plugin-relative operation path such as `contracts/list_contracts`; Aether resolves it for the owning plugin and dispatches through its existing authorization path. Do not accept arbitrary HTTP URLs, hosts, SQL, or command strings from page XML.
- The server returns only page definitions and data the current identity may access. Avoid leaking hidden page names or metadata through an unfiltered catalog.
- Page XML and compiled JSON are untrusted input until validated. Reject unknown elements/attributes according to the schema policy and never interpret them as code.
- Transport uses TLS for remote servers. Local cache encryption and credential storage use platform facilities.
- Logs must omit credentials and sensitive page payloads by default.

## Compatibility and error behavior

The XML source and JSON output each need explicit schema versions. Nexus must handle unknown optional fields, reject unsupported required features cleanly, and show a compatible “update client” or “page unavailable” state when the minimum client/schema version is not met. Aether should preserve old compiled artifacts with their plugin revision and rebuild them when the compiler/schema version changes.

Compilation errors should identify plugin, target directory, file, and XML location. Discovery/API errors should be machine-readable and distinguish authentication expiry, access denial, unsupported schema, missing plugin revision, network failure, and server failure. Cached content should not mask an authorization failure after reconnection.

## Coordinated implementation plan

These are Aether repository changes, tracked here so the Nexus project has one end-to-end plan. Items 0 and 7 are built, and so are the basic parts of 1 to 4; check the code for the rest. What comes next is in the [roadmap](../roadmap.md).

### Aether backend

0. **Native authentication and devices (prerequisite).** Authorization code with PKCE and device code, short-lived access tokens, rotating refresh tokens with reuse detection, a device registry (list, revoke, notify), and a `/api/nexus/v1/` router that accepts only Nexus bearer tokens and ignores cookies. Details in [Security](security.md) section 5 and [Architecture](architecture.md) sections 7 and 8.
1. **Define the page contract.** Add a versioned Nexus page schema and fixtures. Decide page ID uniqueness, deep-link syntax, function/API binding shape, supported components, and cache policy semantics.
2. **Extend plugin loading.** Discover the optional `nexus_pages/` directory and the theme's `nexus` section; parse, validate, and compile to deterministic JSON as part of loading each plugin revision.
3. **Persist compiled artifacts.** Store artifacts under the plugin revision/view area with schema/compiler version metadata. Include them in catalog/revision integrity and cleanup behavior.
4. **Validate bindings.** Ensure `record` sources name models the plugin offers in `[[api]]`, `operation` sources name functions listed under a new `[[nexus.operations]]` block, and roles and capabilities resolve against the plugin manifest. Reject unsafe arbitrary URLs and unsupported UI constructs.
5. **Validate minimum client versions.** Parse `[nexus].min_client_version` and optional per-target overrides as SemVer; return effective requirements in discovery and reject incompatible requests with a structured error.
6. **Validate widget requirements.** Define stable widget IDs and schemas, validate each page's required widgets at compile time, and include required widget IDs in the compiled catalog entry.
7. **Add authenticated discovery.** Provide a versioned endpoint for the current identity's mobile/desktop page catalog, filtered by organization, installed plugin version, visibility, role, effective authorization, client version, and supported widgets.
8. **Add cache validators.** Return stable catalog and page-data validators and support conditional reads (`If-None-Match` or equivalent), always rechecking current authorization before returning `not_modified`.
9. **Define native API call semantics.** Reuse existing plugin/API dispatch and authorization paths. Add narrowly scoped response envelopes or metadata only where needed; do not create a permission bypass for Nexus.
10. **Add validation tooling.** Make `--dry-run`, plugin validation, and any plugin author diagnostics report Nexus page errors consistently with existing page errors.
11. **Onboarding support.** Issue single-use enrollment ids and QR codes from the web admin and profile pages, accept them as a hint in `/auth/authorize`, and (Aether Enterprise) a control-plane lookup from organization to deployment. See [Architecture](architecture.md) section 4.5.
12. **Workspace grouping and device actions.** Group the catalog by workspace as the web launcher does, and parse `[nexus] device` and `device` actions in the page compiler. See [Architecture](architecture.md) sections 7.1 and 5.6.
13. **Document plugin authoring.** Update Aether's plugin docs when the schema stabilizes, while keeping this Nexus doc as the cross-repository roadmap until then.

### Aether Nexus

1. Create separate Slint desktop and mobile app targets with their own entry points.
2. Add shared protocol, page schema/widget catalog, auth, and SQLite cache crates with no UI coupling.
3. Implement server connection, authentication, capability-aware catalog display, and API calls.
4. Implement a safe renderer for the supported compiled JSON widget set; unknown required widgets produce a page-level compatibility error.
5. Add cache opt-in, offline read-only presentation, scoped encrypted persistence, sign-out invalidation, and reconnect refresh.
6. Establish supported OS targets, packaging, update strategy, accessibility, and minimum client versions.

### Suggested delivery sequence

Server work first, cheap experiments before expensive commitments; see [Architecture](architecture.md) sections 13 and 13.2.

0. Prove Slint on mobile with a throwaway spike, alongside steps 1 and 2 (gate A).
1. Agree on the schema and fixture corpus in Nexus; implement Aether compile/validate support, including pages derived from web pages.
2. Add native login and the authenticated catalog endpoint and test them against plugin roles, grants, organization boundaries, and installed versions.
3. Build an online-only desktop vertical slice from pages derived from an existing plugin, and let a pilot group use it for at least four weeks (gate B: is a native client needed, compared with the web app on the same phones?).
4. Only if gate B says so, build the mobile target against the same catalog and schema with mobile navigation/layout.
5. Add opt-in offline read caching only after identity scoping, revocation behavior, and cache clearing are demonstrated.

## Open decisions

| Decision | Starting recommendation |
|---|---|
| Separate `mobile_pages/` and `desk_pages/` or one directory with targets? | **Decided: one `nexus_pages/` directory**, adaptive by size class, with an optional `targets` attribute (default both). See [Responsive pages and themes](responsive-and-themes.md). |
| Does page metadata expose API routes directly? | No. Declare a strict plugin-relative operation path (for example `contracts/list_contracts`); Nexus and Aether resolve and dispatch it. |
| When is XML compiled? | At plugin load/revision creation; “on load” should not mean every server startup or page request. Cache the deterministic JSON result. |
| Which data can work offline? | Explicit, per-page read-cache opt-in, bounded snapshots, and no writes in the first release. |
| How much rendering does Nexus support? | A versioned, deliberately small built-in Slint component set; unsupported pages remain usable in Aether Web. |
| Where is the shared schema implemented? | Prefer a small shared Rust crate only if Aether and Nexus can depend on it without making Nexus part of the server build. Otherwise, lock the schema with fixtures and compatibility tests. |

## Acceptance criteria

- A plugin with no native page directories loads unchanged, and its simple web list and form pages appear in MyAether as derived pages; pages that cannot be derived are reported as web only with a reason.
- A valid `nexus_pages/` page, including its responsive variants, compiles to deterministic, versioned JSON.
- Invalid XML, duplicate target page IDs, missing function bindings, or undeclared required capabilities fail validation with actionable diagnostics.
- The authenticated catalog contains only pages available to the requesting identity and installed plugin revision.
- Manifest minimum client versions validate as SemVer, appear in discovery, and prevent an older desktop/mobile client from opening or invoking an incompatible page.
- Each client reports a versioned widget catalog; pages render only when all required widgets are supported by that target, with unsupported pages reported cleanly.
- Conditional reads report unchanged data only after current authentication and authorization checks; changed validators cause the client to refresh its snapshot.
- A forged client request cannot bypass server-side role, organization, or capability checks.
- Desktop and mobile are separate binaries and can consume the same protocol/schema fixtures.
- An opted-in page can be viewed from a scoped cache offline; mutations are unavailable offline; sign-out/account changes clear or isolate that cache.
- Eligible structured cache data is stored in SQLite, credentials and encryption keys use OS-protected storage, and large offline media uses app-private files indexed by cache metadata.
- Unsupported schema/component versions fail gracefully at page level without crashing the app.
- One binary connects to any deployment by typed address, enrollment QR code or managed configuration; an enrollment code never signs anyone in.
- The catalog groups pages by workspace and omits groups with no permitted page.
- A `device` action fills only its declared input after a user gesture, and an unsupported or denied device feature disables only that action.
