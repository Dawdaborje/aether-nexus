---
title: "Aether Nexus architecture"
status: partly built
---

# Aether Nexus architecture

**Status: partly built.** Built: the crates (section 3), sign-in and devices, the catalog, compiled pages, page data and actions on the
server, profiles, and list pages in the app. Not built: the other widgets, themes, offline storage on disk, device actions and
notifications. The [roadmap](../roadmap.md) has the order; a "needed" mark below may already be built. This document refines
[Desktop and mobile clients](desktop-mobile-clients.md) (the product scope and the Aether work list) and
depends on [Security](security.md) (the threat model and the numbered requirements, `NXS-SEC-nn`, that this document
refers to). Where the three disagree, `security.md` wins on security, and this document wins on structure.

Statements about Aether come from its architecture docs (`api_and_webhooks.md`, `auth_hardening.md`,
`plugin_loading.md`) and are marked **today** (exists) or **needed** (does not exist yet).

## 1. Purpose and shape

Nexus is two native applications, a desktop app and a mobile app, that show an Aether server's plugin pages and send
the user's actions back to it. They are thin on purpose:

- The **server decides** what a person may see and do. The client never holds a rule that the server does not also hold.
- The **plugin declares** the pages. The client never runs plugin code and never interprets plugin-supplied logic.
- The **client renders** a small, versioned set of widgets from compiled JSON, and caches reads only when a page opts in.

```text
                         +------------------------------ Aether server -------------------------------+
 +-----------------+     |  Nexus API (new)            Existing kernel                                 |
 | Nexus desktop   |     |  /api/nexus/v1/...  ---->   identity / roles / record rules / capabilities  |
 | Nexus mobile    | TLS |   discovery                 plugin_manager: pages, record API, functions    |
 |  (Slint + Rust) |<--->|   auth (device-bound)       audit chain, rate limits, scheduler             |
 +-----------------+     |   catalog + page data       SurrealDB (per-organization data)               |
        |                |   operations                                                                |
   OS keychain,          +-----------------------------------------------------------------------------+
   SQLite, files
```

### Goals

1. Two separately shipped binaries sharing every non-UI crate.
2. Every request authenticated and authorized by Aether as a person, exactly like the web app.
3. Plugins add native pages with XML and no client code.
4. A correct, bounded, opt-in offline read cache.
5. A compatibility story (client version, schema version, widget set) that fails per page, never per app.

### Non-goals (first release)

Plugin code on the client. Offline writes. Rendering arbitrary web pages. A web view. Push notifications (designed in
section 12, built later). A tablet-specific layout.

### Anti-goals (a failure even if it works)

- A second authorization system in the client or in a Nexus-only server path that can disagree with the web app.
- A native-only back door: any endpoint that reaches data the web app and token API cannot.
- Unbounded local data: caching that the user cannot see, clear, or that outlives sign-out.

## 2. Key decisions

| # | Decision | Reason |
|---|---|---|
| D1 | Two apps, shared crates, platform traits at the edge. | Different navigation and lifecycles; shared logic is the part worth sharing. |
| D2 | The client talks only to a new versioned **Nexus API** namespace, `/api/nexus/v1/`. It does not call `/api/ui/*` or plugin-internal routes. | A stable contract that can evolve apart from the web UI, and one audited entry point (section 7). |
| D3 | Data binding has two kinds: **`record`** (the existing record API, for list/detail/form on models a plugin offers) and **`operation`** (a plugin function the plugin lists as callable by Nexus). `record` is the default. | The record API already has scopes, field rules, paging, idempotency and OpenAPI. Functions are the escape hatch and need an explicit opt-in. |
| D4 | Pages compile to JSON on the server, once per plugin revision, and the client never sees XML. | Matches plugin loading (immutable revisions); the client parser stays small and fuzzable. |
| D5 | Widgets are a closed, versioned catalog. No expressions, scripts, templating or conditionals in v1 beyond declared visibility rules. | Anything Turing-complete in a page is code that the plugin did not sign. |
| D6 | Login is OAuth-style authorization code + PKCE (desktop and mobile) or device code (headless / no browser), through the system browser, ending in a **device-bound refresh token**. | Aether has no native login today (cookie only); see [Security](security.md) section 5. |
| D7 | The cache is **encrypted by default** and opt-in per page. | A lost phone cannot be wiped remotely; opt-in alone is not enough. |
| D8 | One local **store actor** owns SQLite. All other code asks it. | One writer, no lock bugs, one place to enforce scoping. |
| D9 | The page schema and fixtures live in Nexus (`nexus_page_schema`), and the server compiler is tested against the same fixture corpus. | Avoids making Nexus part of the server build and avoids drift. |
| D10 | No telemetry in v1. Logs are local, redacted, size-bounded, user-exportable. | Least data collected; fewer disclosure paths. |
| D11 | One binary for every deployment. A server is added by typing its address, scanning an enrollment QR code, choosing Aether Enterprise, or managed configuration (section 4.5). A build may carry a default server (`[server]` in `nexus.toml`), which is only a suggestion: any other server can be added. We ship no per-organization builds ourselves; others may make their own ([First run](first-run-and-sign-up.md) section 6). | Per-organization builds multiply signing and release work; the same result comes from managed configuration. A default server lets a new person in without typing an address. |
| D12 | The catalog groups pages by **workspace**, as the web launcher does. A group is presentation, never access (section 7.1). | People think in "HR" and "Accounting", not in plugins; the grouping already exists in `workspace.toml`. |
| D13 | Device features (camera, code scanning, file picking, location) are a closed set of `device` actions that only fill a declared input (section 5.6). | Plugins get useful hardware without device access or client code. |
| D14 | The server **derives** Nexus pages from simple web list and form pages; `nexus_pages/` overrides them or adds pages (section 5.1a). | Authors would otherwise write every screen twice, and most would not. |

## 3. Repository and crate layout

```text
nexus/
├── apps/
│   ├── desktop/            # package aether_nexus_desktop, ships as MyAether (Slint shell, windowing, tray, desktop keystores)
│   └── mobile/             # package aether_nexus_mobile, ships as MyAether  (Slint shell, lifecycle, mobile keystores)
├── crates/
│   ├── nexus_protocol/     # wire types, error codes, version negotiation. No I/O.
│   ├── nexus_page_schema/  # compiled-page types, widget catalog, validator, compat checks. No I/O.
│   ├── nexus_client/       # HTTP client, auth flow state machine, retry/backoff, request signing. Async.
│   ├── nexus_auth/         # token model, refresh logic, device identity. Uses platform traits.
│   ├── nexus_cache/        # store actor, SQLite schema, migrations, scoping, eviction, encryption.
│   ├── nexus_engine/       # catalog, compat filter, page loader, data binding, action dispatch. No UI.
│   ├── nexus_ui_common/    # Slint components and view-models used by both apps; owns the `Theme` and `Responsive` (size class) globals.
│   ├── nexus_platform/     # traits: SecretStore, DataDir, Connectivity, Clock, Notifier, FileOpener,
│   │                       #         Camera, CodeScanner, FilePicker, Location (section 5.6).
│   ├── nexus_platform_*/   # implementations per OS (linux, macos, windows, android, ios).
│   └── nexus_testkit/      # fake server, fixture loader, deterministic clock, in-memory platform.
├── fixtures/               # the shared page / protocol / security fixture corpus (golden files)
├── docs/
└── Cargo.toml
```

### Dependency rules (enforced in CI with `cargo-deny` and a small `cargo metadata` check)

```text
apps/*  ->  nexus_ui_common, nexus_engine, nexus_platform_*
nexus_ui_common  ->  nexus_engine (types only), slint
nexus_engine  ->  nexus_client, nexus_cache, nexus_auth, nexus_page_schema, nexus_protocol, nexus_platform (traits)
nexus_client  ->  nexus_protocol, nexus_auth
nexus_cache   ->  nexus_platform (traits), nexus_protocol
nexus_page_schema, nexus_protocol  ->  serde, semver only  (no async, no I/O, no UI)
nexus_platform_*  ->  nexus_platform (traits), OS crates
```

Nothing below `apps/` and `nexus_ui_common` may depend on Slint. `nexus_protocol` and `nexus_page_schema` have no
network or file access, so they can be fuzzed and compiled to any target. A platform crate is the only place that may
call an OS keychain, file path or connectivity API.

## 4. Client runtime

### 4.1 Layers

```text
 Slint UI (apps/*, nexus_ui_common)        draws; holds no business state
        |  view-model properties + callbacks (UI thread only)
 View-model layer                          maps engine state to Slint models
        |  messages (channels)
 nexus_engine                              session, catalog, page loader, bindings, actions
        |                       |
 nexus_client (network)    nexus_cache (store actor)
        |                       |
 nexus_auth + platform traits (keychain, data dir, connectivity, clock)
```

### 4.2 Threading and concurrency

- Slint owns the UI thread. The engine runs on a Tokio runtime (multi-thread on desktop, a small pool on mobile).
- UI to engine: a bounded `mpsc` of commands (`OpenPage`, `Invoke`, `Refresh`, `SignOut`, ...). Engine to UI: a
  `watch`/event stream of immutable state snapshots that the view-model layer applies via `slint::invoke_from_event_loop`.
- The **store actor** (D8) is a single task owning the SQLite connection, reached through a bounded command channel.
  Reads and writes are serialized; transactions never span an `await` on the network.
- Requests carry a cancellation token tied to the page that asked, so leaving a page cancels its reads.
- Concurrent identical reads (same scope, page, parameters) are **coalesced** into one request.
- Backpressure: every channel is bounded; a full UI channel drops older snapshots, never blocks the engine.

### 4.3 Session and connection state machine

```text
            +-------------+  add server   +-------------+  login ok   +------------+
  start --> | NoServer    | ------------> | Discovered  | ----------> | Active     |
            +-------------+               +-------------+             +-----+------+
                                                  ^                          | 401/refresh fail
                                                  |                          v
                                            server changed             +------------+  re-login
                                            (identity check)           | Locked     | ---------> Active
                                                                       +------------+
   Active has an orthogonal flag:  Online | Offline(stale-ok) | Degraded(server error, backoff)
```

- **Locked** means the app shows no cached content for that account until the user re-authenticates (NXS-SEC-31).
- Online or offline is derived from request outcomes first and the OS connectivity hint second. The OS saying "online"
  never marks data current; only a successful revalidation does.
- Switching account or organization is an explicit transition that closes every open page, cancels every request and
  swaps the cache scope before anything renders (section 9.3).

### 4.4 Page lifecycle

1. **Catalog.** After login the engine requests the catalog with its `client` descriptor (target, app version,
   widget-catalog hash). The server returns only permitted pages, with `min_client_version`, `requires_widgets`,
   revision and ETag. The client re-checks compatibility locally (never trusting itself alone, never trusting the
   server alone): a page that fails either check is shown in a "unavailable" list with a reason.
2. **Open.** Navigation by page id or by route. The engine loads the compiled page (cached by revision), validates it
   against `nexus_page_schema`, and builds a render tree. A validation failure is a page-level error; the shell
   continues.
3. **Read.** Each data source is requested (cache first only when the page has `offline = cache` and the device is offline,
   or for an immediate paint of a stale snapshot with a visible indicator while revalidating).
4. **Act.** A button or form submits an **action**: the engine builds a typed request from the page's declared binding
   and the user's input, sends it, and shows the server's outcome. No optimistic success (section 9.5).
5. **Close.** Cancel requests, drop in-memory page data, keep the cache entry if the page is cacheable.

### 4.5 Onboarding and adding a server

The app starts in `NoServer` with **bundled setup screens**. They are part of the binary, so first start needs no network
and no server can change them. Server-supplied screens before login are not in v1 (NXS-SEC-80): before authentication
there is no identity to authorize against, and a remote setup screen is a phishing surface.

A server is added in one of four ways. All of them end in the same place: `discovery`, the server-identity confirmation
(NXS-SEC-02), then the normal login of [Security](security.md) section 5.2.

| Way | Input | Notes |
|---|---|---|
| Type an address | `https://` URL | The default for self-hosted servers. `http://` only for loopback in development builds (NXS-SEC-03). |
| Scan an enrollment QR code (or open an enrollment link) | `{ "v": 1, "url", "server_id", "enrollment" }` | Generated by the server for a person or an organization. Pre-fills the address and lets the app check `server_id` before login. Carries no credential (NXS-SEC-78). |
| Aether Enterprise | the person's email or organization name | The app asks the Enterprise **control plane** (**needed**) which deployment serves that organization, receives its URL and `server_id`, and continues as if the address had been typed. The control plane never sees passwords; login still happens on the deployment. |
| Managed configuration | MDM app config (Android managed configurations, iOS managed app config, a policy file on desktop) | Presets the address, `server_id`, optional pin (NXS-SEC-04) and allowed login methods. Replaces per-organization builds (D11). No credentials (NXS-SEC-79). |

**Enrollment id.** The `enrollment` value in a QR code is a hint, not a credential. The app passes it to `/auth/authorize`;
the server checks it is unexpired (default 15 minutes), unused and issued for this `server_id`, and may use it to
pre-select the organization or show "you are joining Acme" on its login page. A missing, expired or reused id only removes
the hint; it never blocks, skips or completes a login.

One app can hold several servers and, per server, several accounts. Each `(server_id, account, organization)` is its own
scope (section 9), and switching between them is the scope change of section 9.3.

**Profiles (built).** A profile is one account on one server. The list is in `profiles.json` (id, name, address, `server_id`;
no secret); each sign-in is in the secret store under `nexus/<server_id>/<profile id>/`. Switching starts another engine and
drops the old one with its pages and cached rows. A request already sent is left to finish and its answer is dropped, not
aborted: an aborted token refresh would lose the new token, and the server treats a later use of the old one as theft.
Signing out takes the profile off the list. The server does not send an account name yet, so people tell two accounts on one
server apart by renaming them.

## 5. Page model

### 5.1 Source XML (plugin repository) and compiled JSON (wire)

The plugin author writes XML in `nexus_pages/` (see the client design and [Responsive pages and themes](responsive-and-themes.md)). The server compiler (needed)
turns each file into one JSON document. The **JSON is the contract**; the XML is a plugin authoring convenience.

```xml
<nexus-page schema="1" id="contracts.list" title="Contracts" route="/contracts">
  <data id="rows" kind="record" model="contract" fields="number,customer,status" page_size="50"/>
  <layout kind="list" data="rows">
    <column field="number"   label="Number"/>
    <column field="customer" label="Customer"/>
    <column field="status"   label="Status"/>
  </layout>
  <action id="open" kind="navigate" page="contracts.detail" param_id="$row.id"/>
</nexus-page>
```

Compiled (abbreviated):

```json
{
  "schema": 1,
  "id": "contracts.list",
  "plugin": "contracts",
  "revision": "01J...",
  "title": {"key": "contracts.list.title", "default": "Contracts"},
  "route": "/contracts",
  "requires_widgets": ["column", "list"],
  "offline": {"policy": "none"},
  "data": [{"id": "rows", "kind": "record", "model": "contract",
            "fields": ["number", "customer", "status"], "page_size": 50}],
  "root": {"widget": "list", "data": "rows",
           "columns": [{"field": "number", "label": "Number"}]},
  "actions": [{"id": "open", "kind": "navigate", "page": "contracts.detail",
               "params": {"id": {"from": "row.id"}}}]
}
```

The compiled page never contains a plugin name that differs from its owner, a URL, a host, a SQL string, or a function
path that the owning plugin has not exposed (NXS-SEC-14).

### 5.1a Pages derived from web pages (D14)

Writing every screen twice, once in `pages/` for the web and again in `nexus_pages/`, is the cost most likely to stop
plugin authors from supporting Nexus. So the server compiler **derives** a Nexus page from a web page when it can, and
`nexus_pages/` becomes the place for overrides and for pages the web does not have.

**Today**, a web page in `pages/` is parsed by `parse_page` (`facets/kernel/src/plugin_manager/pages.rs`) into a JSON
component tree. The page records the model it is bound to (`PageDocument.model`), views carry a view type
(`plugin_manager/overlays.rs`, `view_type`), and the server knows the model's fields (`ModelInfo`). That is enough to map
the common cases.

| Web view (**today**) | Derived Nexus page |
|---|---|
| list view of one model | `record` data source with the view's fields; `list` with `presentation="auto"`; column `priority` from field order (first two `1`, next two `2`, the rest `3`) |
| list view that opens a record (`open`, `pane`) | `master_detail` with that list, and a navigate action to the derived detail page |
| form view of one model | `record_detail` for reading and `form` for editing, the same fields and order; `invoke` create, update and delete only for operations the model offers in `[[api]]`, shown through `can.*` facts |
| anything else (kanban, charts, custom components, contributions to another page, several models in one view) | not derived; listed in the plugin's load report as **web only** with the reason |

Rules:

- **Whole or nothing.** A page is derived completely or not at all. A derived page never contains a placeholder for a part
  it could not map.
- **No new power** (NXS-SEC-84). A derived page binds only to models the plugin offers in `[[api]]`, requests only the
  fields the web view shows, has offline policy `none`, and goes through the same validator, limits and catalog filtering as
  a hand-written page. A web page bound to a model the plugin does not offer is not derived.
- **Override.** A `nexus_pages/` file with the same `id` replaces the derived page. A plugin can turn derivation off with
  `[nexus] derive = false`, or for one page with `nexus="false"` on the web page's root element.
- **Identity.** A derived page's `id` is `<plugin>.<web page name>`, its `route` the web route, its title the web title
  key. The compiled JSON marks it `"derived": true` so diagnostics can say where it came from.
- **Deterministic.** The same web page and compiler version always derive the same JSON. The fixture corpus holds golden
  web XML and its derived JSON, and both repositories run it.
- **Offline needs a hand-written page.** Caching is an explicit decision about data on devices, so it is never derived.

### 5.2 Data sources (D3)

| Kind | Binds to | Used for | Server rule |
|---|---|---|---|
| `record` | a model the plugin offers in its `[[api]]` blocks (today) | list, detail, form fields, search | Runs through the record API code: record rules, field rules, paging. Page may request only `fields` the caller may read; others are omitted by the server. |
| `operation` | a plugin function listed under a new `[[nexus.operations]]` (needed) with typed inputs and a declared result shape | reports, computed views, non-CRUD actions | Dispatched through the normal plugin call path (`prepare_call`, capability and role checks, audit). A function not listed there cannot be called by Nexus. |

Compile-time validation (needed): the model is offered; fields exist; the operation is listed; the declared result shape
is valid; every `capability` named is one the plugin declares.

### 5.3 Widget catalog (v1)

Layout: `row`, `column`, `rows`, `columns`, `spacer`, `scroll`, plus the adaptive `grid`, `master_detail`, `section` and the `responsive` variant container (see [Responsive pages and themes](responsive-and-themes.md)). Content: `text`, `icon`, `image`. Interaction: `button`,
`text_input`, `search_input`, `checkbox`, `selection`. Data: `list`, `record_detail`, `form`, `empty_state`.

A `selection` gets its choices in one of two ways. With `data`, from a data source (record or operation): each row is one
choice, its `id` the value sent and its label the first of `name`, `label`, `title` the row has (`hr_leave.leave_ask` picks
the kind of leave this way). Without `data`, in a form on a record source, from the options of the model field it edits; how
the server sends those options to the app is not defined yet (derived create forms use this, so they are not renderable by
a real client until it is).

Each widget has, in `fixtures/widgets/<id>/`: a schema (properties, types, limits), accessibility requirements (role,
label source, focus order, minimum touch target on mobile), the bindings it accepts, and golden render fixtures. A widget
without all four does not ship.

Limits enforced by the validator and by the compiler (NXS-SEC-16): maximum nesting depth 16, maximum 2,000 nodes per
page, maximum 1 MiB compiled page, maximum string length 4 KiB per property, `list` page size at most 200.

### 5.3a Responsiveness

Pages adapt to the window's **size class** (`compact` under 600 dp, `medium` 600 to 839, `expanded` 840 and over), computed on the
client and never sent to the server. The compiled page keeps every variant and every size-prefixed attribute as
`{"base": v, "medium": v2}` objects; the client resolves them at render time, so a resize or rotation needs no request.
Variants can reference but never declare data sources, actions or capabilities, so authorization and caching do not depend on
the window. Details, grammar and limits: [Responsive pages and themes](responsive-and-themes.md).

### 5.4 Bindings and values

- Values flow only through **declared** references: `$row.<field>`, `$param.<name>`, `$input.<field>`, `$data.<id>.<field>`.
  There are no expressions, no arithmetic, no string concatenation. Formatting is per field type (date, decimal,
  currency, enum label) chosen by the schema, with locale from the device and number precision from the server.
- Visibility and enablement (`visible_if`, `enabled_if`) take only a **named server fact**: `can.create`, `can.update`,
  `can.delete` (computed per record or per model by the server), or a boolean field on the record. They are hints; the
  server re-checks every action (NXS-SEC-10).

### 5.5 Actions

`navigate` (to a page id with typed params), `refresh`, `invoke` (a `record` create/update/delete or a listed
`operation`, with typed input from a `form`), `open_external` (a validated `https` URL from a field, shown to the user
before leaving the app; never `file:`, `javascript:` or custom schemes unless the platform crate allows-lists them),
`device` (fills one declared input from the camera, a code scanner, a file picker or location; section 5.6).
Writes need the device to be online and the session fully authenticated. A write that the server rejects shows the
server's error and changes no local state.

### 5.6 Device actions

A `device` action reads one thing from the device into **one input the page declares**. The person then submits the form
through a normal `invoke` action, so the server sees an ordinary write and authorizes it as one.

| `device` kind | Fills | Platform trait |
|---|---|---|
| `camera` | a `file` input (photo or document scan) | `Camera` |
| `scan_code` | a `text_input` (QR or barcode content, as text) | `CodeScanner` |
| `file_pick` | a `file` input | `FilePicker` |
| `location` | a `location` input (one reading, precision `coarse` or `fine` as declared) | `Location` |

```xml
<action id="scan_receipt" kind="device" device="camera" target="$input.receipt"/>
<action id="submit" kind="invoke" source="expense" operation="create"/>
```

Rules (NXS-SEC-81, NXS-SEC-82):

- The plugin lists the device kinds it uses in `plugin.toml` (`[nexus] device = ["camera", "scan_code"]`). The compiler
  refuses a page that uses an unlisted kind or targets an input that does not exist or has the wrong type.
- Each use needs a user gesture on that action. Device actions never run on page open, in the background or from a deep link.
- The result goes only into the target input, where the person sees it before submitting. Nothing is uploaded by the
  device action itself.
- The platform crate shows the operating system's permission prompt with the **app's** purpose text, and handles denial and
  later revocation. A denied or missing feature disables that action with a reason; the rest of the page works.
- Photos are re-encoded in the platform crate and their metadata (including EXIF location) is removed before they reach the
  input. Files obey the limits of NXS-SEC-60.
- Not plugin-accessible in v1: biometrics (used only by app lock, section 5.5 of [Security](security.md)), continuous location,
  background tasks, contacts, microphone, Bluetooth and NFC.

Device kinds are part of the widget catalog for compatibility: the compiled page lists them in `requires_device`, and a client
without one shows that action disabled with "not supported on this device" instead of failing the page.

### 5.7 Internationalization and accessibility

Titles and labels are keys with defaults; the server resolves them for the user's language when it can (Aether has a
localization facet), else the client uses the default. Every widget must expose an accessible name and role, support
platform text scaling, and be usable by keyboard (desktop) and screen reader. Accessibility is a release criterion for a
widget, not a later pass.

## 6. Compatibility model

Three independent versions, each checked at a defined point:

| Version | Declared by | Checked by | On mismatch |
|---|---|---|---|
| Page schema (`schema`) | compiled page | client validator | page-level "unsupported page format", app continues |
| Widget set (`requires_widgets`) | compiled page | server at catalog time **and** client at open | page listed as unavailable with the missing widget ids |
| Client version (`min_client_version`) | plugin `[nexus]` (per target) | server on catalog and on every request; client on open | page shows "update the app"; server answers `client_version_unsupported` |

The client sends its descriptor on every request as headers (the server must treat these as **claims**, never as proof):
`X-Nexus-Target`, `X-Nexus-Client-Version`, `X-Nexus-Widgets` (hash of the supported-widget catalog), `X-Nexus-Protocol`.
Because a modified client can lie, version checks are **compatibility aids and policy hints**, not security controls. The
security of an operation never depends on the client being a particular version (NXS-SEC-11). Where a hard cut-off is
required (a security fix), the server enforces a **minimum supported client version** at login and on refresh, and refuses
to issue or refresh tokens below it.

## 7. Protocol

All paths are under `/api/nexus/v1/`. All bodies are JSON, UTF-8, with a size cap per endpoint. Every request except
`discovery` requires `Authorization: Bearer <access token>`. Every response carries `X-Request-Id`, echoed in the
server audit row so that a user-visible error code can be traced.

| Endpoint | Purpose |
|---|---|
| `GET /discovery` | Unauthenticated, cacheable. Server identity (stable `server_id`), supported protocol range, auth methods, minimum client versions, whether organizations are selectable, server time. |
| `POST /auth/authorize` + `/auth/token` | Authorization code + PKCE (browser-mediated) and refresh. See [Security](security.md) section 5. |
| `POST /auth/device` | Device-code start and poll, for clients without a usable browser. |
| `POST /auth/revoke` | Sign out this device (revokes the refresh token family). |
| `GET /devices`, `DELETE /devices/{id}` | A person lists and revokes their own devices (also surfaced in the web profile page). |
| `GET /catalog` | Permitted pages for this identity, organization and client descriptor. Supports `If-None-Match`. |
| `GET /theme` | The active organization theme compiled to the native subset (colours as sRGB, per-size-class tokens). Immutable per revision, `ETag`, `Cache-Control: private`. Applied after login, before the first page. |
| `GET /pages/{id}` | The compiled page for a revision. Immutable per revision; `Cache-Control: private`. |
| `GET /pages/{id}/data/{source}` | Reads a data source (`record`) with `filter`, `after`, `limit`. Supports `If-None-Match`. |
| `POST /pages/{id}/actions/{action}` | Runs an action (a record write or listed operation) with typed input. Supports `Idempotency-Key`. |
| `GET /blobs/{ref}` | Authorized media or attachment download (for the app-private file store). |

Rules:

- **Page-scoped addressing.** Data and actions are addressed by **page id + source/action id**, never by plugin path. The
  server resolves the owning plugin and the binding from the compiled page, so a client cannot call anything a page does not
  declare (NXS-SEC-13/14). The server answers `404` for a page the caller cannot see (no existence leak).
- **Errors** are `{ "error": { "code", "message", "request_id", "retry_after"? } }`. Codes: `unauthenticated`,
  `session_locked` (step-up needed), `denied`, `not_found`, `invalid`, `conflict`, `rate_limited`,
  `client_version_unsupported`, `schema_unsupported`, `revision_gone`, `server_error`, `maintenance`.
- **Conditional reads.** `ETag` is an opaque revision. `304`/`not_modified` is returned only after the full authorization
  path has run (NXS-SEC-26). The ETag is scoped to the identity so it cannot confirm data to another caller.
- **Paging** uses an opaque `after` cursor over a stable order, as the record API does today.
- **Idempotency** keys on writes, 1 to 200 visible characters, kept 24 hours, as the record API does today.
- **Time.** The server returns its time in `discovery` and in an `X-Server-Time` header. The client uses it only to detect
  gross clock skew for token expiry display, never for authorization.

### 7.1 Catalog grouped by workspace

**Today** an Aether workspace is a `workspace.toml` that packages plugins and sets `group_label`, `group_icon` and a `launcher`
style, and the web launcher groups app tiles by workspace (`facets/core_api/src/apps_api.rs`). The catalog uses the same
grouping, so a person sees "Human Resources" and "Accounting" instead of a list of plugins:

```json
{
  "etag": "...",
  "groups": [
    {"id": "hr", "label": "Human Resources", "icon": "users", "pages": ["hrms.dashboard", "hrms.payslips"]},
    {"id": "accounting", "label": "Accounting", "icon": "calculator", "pages": ["accounting.invoices"]}
  ],
  "pages": [ { "id": "hrms.dashboard", "title": {...}, "route": "/hr", "revision": "...", "...": "..." } ],
  "unavailable": [ { "id": "accounting.reports", "reason": "client_version_unsupported" } ]
}
```

- A plugin outside any workspace forms its own group, labelled with the plugin's label.
- A group is listed only if at least one of its pages is permitted to the caller. An empty group is omitted, so the catalog
  does not reveal which workspaces are installed (NXS-SEC-83).
- Choosing a group is **presentation only**: it filters navigation and search, sends no request, and does not change the
  organization or the cache scope. Organization switching stays the scope change of section 9.3.
- With one group the app skips the picker. With several, the compact class shows a group picker on the start screen; medium
  and expanded show groups as sections of the rail or sidebar.

## 8. Server-side changes (Aether), mapped to existing code

All are **needed** and are listed in the client design's backend plan; this is where they would sit.

| Change | Where (today's neighbour) |
|---|---|
| Parse `[nexus]`, `[[nexus.operations]]`, `nexus_pages/`, the theme's `nexus` section | `plugin_manager/models/plugin_def.rs`, plugin revision loader, validation and `--dry-run` |
| Page compiler and compiled-artifact storage | alongside compiled page views under `app_dir/views/<plugin>/<version>/`; deterministic output; schema version in the file |
| `/api/nexus/v1/*` router | new module in `facets/core` next to `api_tokens_api.rs`; reuses `prepare_call` and the record API code, never a parallel path |
| Native auth (code+PKCE, device code, refresh families, device registry) | new, next to `facets/core/src/access/api_token.rs`; ends in `create_session`-level policy so MFA applies (`auth_hardening.md`) |
| Catalog filtering | joins installed plugin revision, roles, record rules and `can.*` facts for the caller |
| Derived pages (section 5.1a) | the page compiler reads the parsed web page tree from `plugin_manager/pages.rs` (`parse_page`) and model fields from `overlays.rs`; the "web only" reasons go into the plugin's load problems |
| Catalog grouping (section 7.1) | reuses the workspace grouping of `facets/core_api/src/apps_api.rs` |
| Enrollment ids (section 4.5) | issued from the web admin and profile pages; checked in `/auth/authorize`; single-use, short-lived, audited |
| `[nexus] device` and `device` actions (section 5.6) | plugin manifest parsing and the page compiler |
| Enterprise control plane lookup (section 4.5) | Aether Enterprise only; maps an organization to its deployment URL and `server_id` |
| Audit | `plugin_calls.user_agent` already carries `token:<id>; ...`; add `nexus:<device_id>; <client>/<version>` and keep the audit chain input unchanged |
| CSRF | The Nexus API uses bearer tokens only and ignores cookies, so it needs the same exemption logic as the token endpoints, with the cookie-ignored rule (NXS-SEC-05) |
| Rate limits | per device and per user, in addition to the per-address budget |

If Aether Enterprise adds multiple organizations per installation, the catalog and tokens are organization-scoped and the
client's organization switch (section 9.3) is a real feature; in a single-organization installation it is a no-op.

## 9. Local data

### 9.1 Stores

| Data | Store | Protection |
|---|---|---|
| Refresh token, cache key material, device key | OS secret store (`SecretStore` trait) | OS-protected; biometric or device-unlock bound where the platform supports it |
| Structured cache and metadata | SQLite (encrypted, SQLCipher-class) | Key from the secret store; never written next to the database |
| Large offline files | app-private file store, encrypted at rest per file | Key derived from the cache key |
| Non-secret settings | a small settings file or the OS preferences | No secrets |

### 9.2 Cache schema (sketch)

```text
scopes(scope_id, server_id, account_id, organization_id, created_at)            -- one row per signed-in scope
catalog(scope_id, etag, fetched_at, body)
pages(scope_id, page_id, plugin, revision, schema, body, fetched_at)
snapshots(scope_id, page_id, source_id, params_hash, etag, fetched_at,
          expires_at, size, body)                                               -- body encrypted
blobs(scope_id, blob_ref, etag, path, size, expires_at)
meta(key, value)                                                                -- schema version, last vacuum
```

Every query takes a `scope_id`; there is no API in `nexus_cache` that reads across scopes. Migrations run in a transaction
before the store accepts commands. Snapshot replacement is a single transaction (write new, delete old). Eviction by age
first, then least recently used until under the size cap.

### 9.3 Scope changes

Sign-out, account switch, server removal and organization switch run one routine: close pages, cancel requests, then
**delete** (sign-out, server removal) or **lock** (switch) the scope's rows and wipe its in-memory data. Deletion
overwrites the key material before removing it, so the data is unreadable even if file blocks linger.

### 9.4 Offline policy

A page's `offline.policy` is `none` (default) or `cache`. `cache` also requires `max_age` (bounded by a server and a
client ceiling, default 24 hours, ceiling 7 days) and a `sensitivity` label (`normal` or `restricted`). `restricted` data
may be cached only when the platform can bind its key to device unlock or biometrics; otherwise it is not persisted
(NXS-SEC-33). The client shows the age of any offline snapshot and the state "offline, may be out of date".

### 9.5 Writes while offline

Disabled. The UI does not queue them and does not claim success. A later write-sync design (queue, idempotency keys,
replay-time authorization, conflict UI) is a separate document.

## 10. Failure behavior

| Situation | Behavior |
|---|---|
| Network down | Shell opens; cacheable pages show stale snapshot with indicator; others show "unavailable offline". |
| `401 unauthenticated` with a valid refresh | Refresh once, replay once, else lock. |
| Refresh fails with `invalid_grant` / device revoked | Lock the scope, delete the refresh token, require login. Cached data is wiped if the user's policy says so (default: wipe on revocation). |
| `403 denied` for a cached page | Remove the cached page and snapshots for that page; show "no access". Never serve a snapshot after a denial. |
| `client_version_unsupported` | Page or whole app shows an update prompt; no data is shown for the affected page. |
| `schema_unsupported` / widget missing | Page-level compatibility message. |
| Server returns invalid JSON or a page that fails validation | Treat as a failed request; keep the previous valid page revision; report in the details view. |
| `revision_gone` | Re-fetch the catalog and page. |
| Server identity changed (`server_id` or TLS identity) | Stop, show a prominent warning, require explicit user confirmation, never reuse tokens (NXS-SEC-02). |
| Storage full or corrupt database | Drop the cache (it is rebuildable), keep credentials, tell the user. |

Retries use capped exponential backoff with jitter, honor `Retry-After`, never retry non-idempotent writes without an
idempotency key, and stop when the user leaves the page.

## 11. Testing and quality gates

1. **Schema fixtures** (`fixtures/`): valid and invalid pages per widget, golden compiled JSON from golden XML. The
   Aether compiler and `nexus_page_schema` both run the corpus in CI (contract test in each repository).
2. **Fuzzing** of the compiled-page parser and the protocol decoders (`cargo-fuzz`); a corpus of hostile inputs: deep
   nesting, huge strings, unknown enums, duplicate keys, invalid UTF-8, zip-bomb-like repetition.
3. **Fake server** (`nexus_testkit`) implementing the Nexus API for engine tests: token expiry, refresh races, 304
   handling, revocation, revision change, version rejection, slow and failing responses.
4. **Cache tests**: scope isolation (property test: no query returns a row from another scope), sign-out wipes,
   crash-safe replacement, migration up and a refusal to open a newer schema.
5. **Render tests**: golden screenshots per widget per target, plus an accessibility tree check.
6. **End-to-end** against a real Aether in CI once the server work exists (the server repository's `tests/e2e/` style).
7. **Security tests**: the checklist in [Security](security.md) section 14 is automated where possible and gates a release.

## 12. Build, release and operations

- Reproducible builds with a locked `Cargo.lock`; `cargo-deny` (licenses, advisories, bans), `cargo-vet` or equivalent for
  new dependencies, and `cargo audit` in CI.
- Signed releases per platform (code signing, notarization, Play and App Store signing). Auto-update only from a signed
  channel; updates are verified before install; downgrade is refused.
- Crash reports are off by default; a user-triggered "export diagnostics" produces a redacted bundle.
- Optional **push** (later): a content-free "something changed" ping through the platform push service that makes the
  client revalidate; the payload never carries data, because platform push providers see it.
- Server operators control client policy through server settings: minimum client version, allowed auth methods, maximum
  offline age, whether offline caching is allowed at all, and a per-device revocation list.

## 13. Delivery order

> **What happened:** the desktop and Android apps were built together, before gate B. Neither gate has a recorded answer yet. The current order is
> in the [roadmap](../roadmap.md); the list below is the original plan.

The server side comes first, because it is useful whatever happens to the clients: native login, devices, the catalog and
page-scoped data serve any future client. The cheap experiments come before the expensive commitments, and two gates
(section 13.2) can stop or redirect the work.

0. **Slint mobile spike** (throwaway, runs alongside steps 1 and 2). A form page with a text input and a long list, built
   from hand-written compiled JSON, on Linux desktop, Android and iOS. Pass bar: screen reader reads every control, IME and
   text selection work, a 1,000-row list scrolls at 60 FPS on an inexpensive Android phone. Nothing later depends on the
   spike's code. Ends at **gate A**.
1. Fixture corpus, `nexus_protocol`, `nexus_page_schema`, the validator and the fuzz targets. Aether compiler against the
   same corpus, including the **derived pages** of section 5.1a.
2. Aether: native auth, device registry, catalog and page endpoints with the security tests in section 14 of the security
   document passing **before** any client talks to it.
3. `nexus_client`, `nexus_auth`, `nexus_cache`, `nexus_engine` against the fake server, then the real one.
4. Desktop vertical slice: login, catalog, list and detail pages, online only. Its pages are **derived** from an existing
   plugin's web pages, with no `nexus_pages/` written, which tests section 5.1a on real plugins. A pilot group uses it for
   their daily work for at least four weeks. Ends at **gate B**.
5. Mobile app on the same engine (only if gate B says so).
6. Opt-in offline reads, after scope isolation, wipe-on-revoke and key handling are demonstrated by tests.
7. Writes (`invoke`), then operations, then `device` actions, then push.

Onboarding by typed address ships with step 4. Enrollment QR codes and managed configuration follow with step 5, and the
Enterprise control plane lookup when that service exists.

### 13.2 Decision gates

| Gate | When | Question | If no |
|---|---|---|---|
| A | end of step 0 | Does Slint meet the mobile bar (accessibility, text input, scrolling on the reference phone)? | Keep the plan and every non-UI crate; choose another toolkit for the mobile shell before step 5. The desktop work continues. |
| B | end of step 4 | Does the pilot need what only a native client gives: device-bound credentials in the OS keychain, encrypted offline reads, device actions, or speed the web app cannot reach on the reference phone? Compare against the Aether web app used on the same phones, installed to the home screen. | Pause steps 5 to 7. Put the effort into making the web app work well on small screens instead. The server work of steps 1 and 2 stays and is not wasted. |

Each gate's answer, with the evidence (spike recordings, pilot notes, measured numbers), is written into this section
before the next step starts.

### 13.1 Performance targets

Engineering targets, not measurements. Measured on an inexpensive Android phone as well as desktop, with large lists and a
throttled network.

| Operation | Target |
|---|---:|
| Navigate to a page whose compiled JSON is cached | under 50 ms to first frame |
| Common cache query | under 20 ms |
| Frame budget | 16.7 ms at 60 Hz, 8.3 ms at 120 Hz; no JSON decoding or cache I/O on the UI thread |
| Cached start to first usable screen | under 1 s on desktop, under 2 s on the reference phone |
| Background refresh | never blocks input |

Measure the whole path: server time, transfer, decoding, binding and rendering, reported separately.

## 14. Open questions

| Question | Recommendation |
|---|---|
| Slint maturity on mobile (accessibility, IME, text selection, platform integration) | Answered by step 0 and gate A of section 13. If it fails the bar, keep `nexus_engine` and replace only the mobile shell. The crate boundaries above make that possible. |
| Is a native client needed now, or would a web app that works well on phones do? | Answered by gate B of section 13.2, with a pilot, not by argument. |
| Plugins will want widgets the catalog lacks (charts, calendar, kanban, dashboards) | Add a widget only when at least two plugins need it, and only with its schema, accessibility notes and golden fixtures (section 5.3). Until then such pages stay web-only and are listed as such. Never answer the pressure with expressions or scripts in pages (D5). |
| Should derived pages also cover models a web page reads but does not offer in `[[api]]`? | No in v1 (section 5.1a). Revisit once derived pages have been used in the pilot. |
| Server-supplied setup screens before login | Not in v1 (NXS-SEC-80). Revisit only with signed, pre-login-safe pages and a review. |
| Aether Enterprise control plane | Does not exist yet. Typed address, QR and managed configuration work without it. |
| Whether Aether Enterprise needs organization switching in the client | Design for it (scopes already carry `organization_id`); ship single-organization first. |
| SQLCipher licensing and platform builds | Decide with the first spike; keep encryption behind the `nexus_cache` interface so the library is replaceable. |
| One schema crate shared with Aether vs. fixtures only | Fixtures only (D9). Share a crate later if the two repositories gain a common release process. |
