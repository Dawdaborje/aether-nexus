---
title: "Aether Nexus security design"
status: proposal
---

# Aether Nexus security design

**Status: proposal.** Part of what it asks for is built (sign-in, devices, per-profile key storage), but nobody has gone through the
checklist yet; that happens before 1.0 ([roadmap](../roadmap.md)). This document is the threat model and the security requirements for Nexus and for the Aether server
work it needs. Requirements are numbered `NXS-SEC-nn` (numbers 19, 24, 28 and 29 are unassigned and reserved) and are referenced from [Architecture](architecture.md). A
requirement says **must** when a release is blocked without it, **should** when it is expected unless a recorded reason
says otherwise. Statements about Aether marked **today** come from its architecture docs; **needed** means it does not
exist yet. Verify them against the code before relying on them.

## 1. Scope and principles

In scope: the desktop and mobile apps, the Nexus API on the Aether server, the compiled page format, the local cache, and
the build and release chain. Out of scope: the security of Aether's existing web app, plugin sandboxing and the database
(they are assumed to hold; Nexus must not weaken them), and the user's device being fully compromised by malware with root.

Principles, in the order they win when they conflict:

1. **The server is the only authority.** Anything the client knows, hides, enforces or checks is presentation. A modified
   client must gain nothing.
2. **No new power.** A Nexus request can do what the same person can do in the web app or with a scoped API token, never
   more, and never through a path the web app does not also have.
3. **Fail closed.** Unknown, malformed, unsupported or unauthorized means refuse, and say so to the user, not to the attacker.
4. **Least data.** Collect, cache, log and transmit the minimum. The default for caching, logging and telemetry is off.
5. **Contain the damage.** Short-lived credentials, revocable per device, encrypted local data, bounded sizes.

## 2. Assets

| Asset | Why it matters |
|---|---|
| Business data in the user's organization (records, files) | The reason attackers care; may be personal or regulated data |
| Account access (password, passkey, MFA, refresh token) | Lets an attacker act as the person |
| Cached snapshots and blobs on the device | A second copy of data outside the server's control |
| Server identity trust (which server the app talks to) | A fake server can harvest credentials and show false data |
| Page definitions | If forged, they steer users to wrong actions or exfiltrate through bindings |
| Audit trail | Needed to answer "who did this and from what device" |
| Release and update channel | A bad update is a bad app on every device |

## 3. Actors and threats

| Actor | Capabilities assumed | Main threats |
|---|---|---|
| Remote network attacker | Controls or observes the network, DNS, Wi-Fi | Interception, downgrade, fake server, replay |
| Malicious or compromised plugin author | Can ship `nexus_pages/` and manifest entries | Forged page that calls another plugin, reads hidden data, phishes, crashes the client, large payloads |
| Malicious or compromised server | Controls responses to the client | Crafted JSON to exploit the parser, fake pages, tracking, forcing a downgrade |
| Authenticated but low-privilege user | Valid account, modified client | Privilege escalation, reading other users' or organizations' data, bypassing hidden UI |
| Thief or finder of a device | Physical access, possibly unlocked device | Reading cache, using a live session, extracting keys |
| Other app on the same device | Same user, different sandbox (or rooted) | Reading files, clipboard, screenshots, intents, deep links |
| Phisher | Sends links or QR codes | Malicious deep link, fake login |
| Supply-chain attacker | Compromises a dependency, CI or a release | Malicious code in the client or in an update |
| Insider with server-side access | Operator or administrator | Out of scope for confidentiality of server data; in scope for audit of device actions |

### Threat to control map (summary)

| Threat | Controls |
|---|---|
| Stolen refresh token reused elsewhere | Device-bound, rotated, reuse detection kills the family (5.3); stored only in the OS secret store (9.1) |
| Fake server | Stable `server_id`, TLS, identity-change warning, no cross-server token reuse (7.2) |
| Plugin forges a page to call another plugin | Page-scoped addressing; owning plugin from the compiled artifact; operations must be listed (6.3) |
| Modified client escalates | Every request re-authorized; version and widget headers are claims only (6.1) |
| Parser exploit through hostile JSON | Strict schema, hard limits, fuzzing, memory-safe Rust, no `unsafe` in decoders (8) |
| Lost phone | Encrypted cache, key in the secret store bound to unlock, short offline age, revoke on next contact (10) |
| Malicious deep link or QR | Deep links never act without confirmation or authentication (11.2) |
| Bad update | Signed updates, downgrade refused, reproducible builds, pinned CI actions (13) |

## 4. Trust boundaries

```text
[ User ] -> [ App process: UI | engine | store actor ] -- TLS --> [ Nexus API ] -> [ kernel auth + plugin path ]
                |                    |
                | platform traits    +--> [ SQLite (encrypted) + file store ]
                v
        [ OS secret store ]
```

Untrusted input crosses at three places: the network response (everything the server sends, including a "genuine"
server's page definitions, since they originate in plugin code), the deep link / intent / URL handler, and the local files
(a file on a shared or rooted device). Each is validated at the boundary and then treated as data, never as code or as
paths.

## 5. Authentication

### 5.1 Why a new flow is needed

**Today** Aether has two credentials: a browser session cookie (`aether_session`) and API tokens (`aet_` plus 64 hex,
Bearer, accepted only on `/api/plugins/{plugin}/{function}` and `/api/v1/...`, never able to create tokens). A native client
cannot use the cookie safely, and a long-lived static token pasted into an app is a poor credential for a phone: it is not
device-bound, not rotated, and the token endpoints do not serve pages or the catalog. **Needed:** a native login that
produces short-lived access tokens and a rotating, device-bound refresh token, and that goes through the same
`create_session` policy point where multi-factor and organization policy are enforced (`auth_hardening.md`, proposal).

### 5.2 Login: authorization code with PKCE (decided)

1. The app generates a random `code_verifier` (at least 256 bits), the `code_challenge` (S256), a `state` and a `nonce`,
   and a **device key pair** (5.4).
2. It opens the **system browser** (never an embedded web view) at the server's authorize URL, with
   `redirect_uri` set to a claimed scheme the app owns: a loopback `http://127.0.0.1:<random port>/cb` on desktop
   (RFC 8252) and an app-claimed universal/app link on mobile. A custom URL scheme is a fallback only where claimed links
   are unavailable.
3. The user signs in on the server's own page, so every existing method works unchanged (password, magic link, identity
   provider, and the second factor once built). The app never sees the password or the factor.
4. The server redirects with a single-use `code` valid for at most 60 seconds, bound to the `code_challenge` and the
   redirect URI.
5. The app calls `/auth/token` with the `code`, the `code_verifier` and a signed proof with the device key. The server
   returns an access token (lifetime 10 minutes), a refresh token, and the device id.
6. The app verifies `state`, rejects any response whose `server_id` differs from the server it started with, and stores the
   refresh token in the OS secret store.

**Device-code flow** (`/auth/device`) is for desktops without a usable browser or for a headless install: the app shows a
short code and URL, the person approves on another device, and the app polls. The code is single-use, expires in 10 minutes,
is shown with the requesting device's name and address for the person to check, and polling is rate limited.

| ID | Requirement |
|---|---|
| NXS-SEC-06 | **must** Use authorization code with PKCE (S256) or device code. No password grant, no implicit grant, no credentials entered into the app, no embedded web view for login. |
| NXS-SEC-37 | **must** The login page and the server enforce the organization's multi-factor policy. A native login must not be a way around it: tokens are issued only from a `full` session. Creating or raising a device's access needs a recent factor when policy requires it. |
| NXS-SEC-38 | **must** `state`, `nonce` and redirect URI are verified; the loopback listener binds to `127.0.0.1` only, accepts one request, and closes. |

### 5.3 Tokens

| Token | Form | Lifetime | Storage (server) | Storage (client) |
|---|---|---|---|---|
| Access | opaque, `aen_` + 256-bit random | 10 minutes | SHA-256 only | memory only, never persisted |
| Refresh | opaque, `aer_` + 256-bit random | idle 30 days, absolute 90 days (server settings) | SHA-256 only, with family id | OS secret store only |
| Device key | asymmetric key pair | life of the device registration | public key | private key in the secret store (hardware-backed where available) |

- **Rotation.** Every refresh returns a new refresh token and invalidates the old one. The previous token is remembered for
  a short grace window (30 seconds) to survive a lost response.
- **Reuse detection.** Presenting an already-used refresh token outside the grace window means theft or a fork of the app
  state. The server revokes the whole **family** (all tokens of that device registration), writes an audit row, and the
  next call from either copy fails. The person is told on the web profile page.
- **Prefixes** make a leaked token recognizable to secret scanners, as `aet_` already does.
- **Binding.** The refresh request carries a signature over a server nonce with the device key (proof of possession,
  compatible with DPoP-style binding). A stolen refresh token without the device key cannot be used on hardware-backed
  platforms. Where no hardware-backed key exists, the binding still stops casual copying and the rest of the controls apply.
- **Scope.** A Nexus token carries the person, the organization, the device id and the `nexus` audience. It is **not
  accepted** on `/api/ui/*`, `/api/plugins/*` or `/api/v1/*` and an `aet_` token is not accepted on `/api/nexus/*`
  (NXS-SEC-05).

| ID | Requirement |
|---|---|
| NXS-SEC-05 | **must** The Nexus API accepts only `Authorization: Bearer` tokens with the Nexus audience and **ignores cookies completely**; a request with a session cookie is not treated as Nexus-authenticated. This keeps CSRF out of scope for the Nexus API, as for the token endpoints today (`csrf.rs`). |
| NXS-SEC-07 | **must** Refresh tokens rotate on every use; reuse outside the grace window revokes the family and is audited. |
| NXS-SEC-08 | **must** Access tokens live at most 15 minutes and are never written to disk, logs or crash output. |
| NXS-SEC-09 | **must** Tokens are stored hashed on the server; a token is shown once. |
| NXS-SEC-39 | **should** Refresh requires proof of possession of the device key. |

### 5.4 Device registration and control

Each installation is a **device** with an id, a name, a platform, the app version, a created time, a last-used time and
address. A person sees their devices in the web profile and in the app, and can **revoke** one (deletes its refresh
family and device key; the access token expires in at most 10 minutes). An organization administrator can revoke any
device of any member and can disable Nexus access for the organization or for a role. Deactivating a person ends all
their devices, like tokens today (the current 30 second propagation across servers applies and is documented).

| ID | Requirement |
|---|---|
| NXS-SEC-40 | **must** Devices are listed, nameable and revocable by the person and by an administrator; every revocation is audited. |
| NXS-SEC-41 | **must** New device sign-in notifies the person (email or in-app) with device, place (coarse) and time. |
| NXS-SEC-42 | **should** An administrator can require device approval and can cap devices per person. |

### 5.5 App lock and local unlock

The app offers an **app lock** (device passcode or biometrics through the platform) required to open after a configurable
idle time. Biometrics unlock a local secret in the platform's keystore; they are never sent to the server. The cache key
(9.2) is released only after the lock is satisfied when the organization requires it.

| ID | Requirement |
|---|---|
| NXS-SEC-34 | **should** App lock is available, organization-enforceable, and gates the cache key. |

## 6. Authorization

### 6.1 The server decides, on every request

Every Nexus API call is authorized by Aether for the caller: person, organization, installed plugin revision, role,
record and field rules, capability, and rate. A response is built from what that caller may see. There is no "trusted
client" mode and no client-supplied authorization data (roles, capabilities, "I am version X") is believed.

| ID | Requirement |
|---|---|
| NXS-SEC-10 | **must** Authorization is evaluated on every request, including `not_modified` answers, and ignores any client-declared role, capability, plugin, organization or version. |
| NXS-SEC-11 | **must** Client version, target and widget headers are never an authorization input. Where a version must be refused (security fix), the server refuses to issue or refresh tokens below its minimum and answers `client_version_unsupported`. |
| NXS-SEC-12 | **must** Rate limits per device, per person and per address, with `Retry-After`; failed authentication counts against the address; limits apply to `discovery` too. |

### 6.2 Record and field rules

`record` bindings go through the record API code **today**, so record rules, field rules, workflow and `checks` apply. A
field the caller may not read is absent from the response (and a filter on it is refused); one they may not write is
refused. The catalog and compiled pages never reveal a hidden page's id, title or existence.

| ID | Requirement |
|---|---|
| NXS-SEC-15 | **must** Nexus data reads and writes use the same record, field and workflow rules as the record API; a page cannot request a field or filter the caller cannot use. |
| NXS-SEC-43 | **must** A page, model, field or operation the caller may not access answers `404` (not `403`) wherever existence would leak. |

### 6.3 Page-scoped addressing and operations

The page declaration is a plugin author's claim, so the server treats it as untrusted until it checks it twice: at
**compile time** (load) and at **request time** (dispatch).

- Data and actions are addressed as `page id + source/action id`. The server finds the compiled page for the installed
  revision, takes the **owning plugin from that artifact**, and executes the declared binding. The client cannot name a
  plugin, a function, a model, a URL or a path.
- A `record` binding is valid only for a model the plugin offers in `[[api]]` and only with the operations offered.
- An `operation` binding is valid only for a function the plugin lists in `[[nexus.operations]]` (needed), with typed
  inputs and a result shape. A function not listed cannot be reached from Nexus even if it exists and the caller could
  call it elsewhere.
- Plugin-relative paths are validated against an allow-list of declared names; traversal-like, empty, absolute or
  undeclared names fail validation. No value from a page is ever interpolated into SQL, a path, a command or a URL.
- Capabilities named by a page are checked against what the plugin declared. The kernel still enforces capabilities
  exactly as it does for a plugin call.
- A plugin author cannot make a page that calls a **different** plugin; cross-plugin calls remain plugin-to-plugin inside
  the kernel, which keeps capability checks.

| ID | Requirement |
|---|---|
| NXS-SEC-13 | **must** Data and action requests are addressed by page and source/action id; the owning plugin and binding come from the server's compiled artifact for the caller's installed revision. |
| NXS-SEC-14 | **must** A compiled page contains no URL, host, SQL, command, path or function name outside the plugin's declared allow-list, and validation fails closed with file and line. |
| NXS-SEC-44 | **must** Only functions listed under `[[nexus.operations]]` and models offered under `[[api]]` are reachable from Nexus; each write binding names the capability it needs and the kernel checks it. |
| NXS-SEC-18 | **must** Writes accept an `Idempotency-Key`; the same key with a different body is refused (as the record API does today). |
| NXS-SEC-84 | **must** A page derived from a web page ([Architecture](architecture.md) section 5.1a) has no more power than a hand-written one: `record` bindings only, to models offered in `[[api]]`, only the fields the web view shows, offline policy `none`, and the same validator, limits and catalog filtering. A web page that cannot be mapped whole is not derived. |

### 6.4 Audit

Every Nexus request is audited as the person with `nexus:<device_id>; <client>/<version>` in the call's user agent column
(the existing convention for tokens), tied to data access rows by the request id, so the audit chain's input format does not
change. Token issue, refresh, reuse detection, revocation, device registration and failed authentication are audited. The
client shows the user-visible `request_id` on errors so support can find the row.

| ID | Requirement |
|---|---|
| NXS-SEC-17 | **must** Requests, auth events and revocations are audited with person, device, organization and request id, within the audit chain. |

## 7. Transport

### 7.1 TLS

| ID | Requirement |
|---|---|
| NXS-SEC-01 | **must** Remote servers use TLS 1.2 or later (prefer 1.3) with certificate validation by the platform trust store. No option to skip validation. |
| NXS-SEC-03 | **must** No plaintext HTTP, except `http://localhost`/loopback for development builds only, compiled out of release builds. Redirects across hosts or from https to http are refused. |
| NXS-SEC-04 | **should** An organization may pin its server's public key (or an enterprise CA) through managed configuration; pinning is a deployment option with a documented rotation process, not a default (a wrong pin locks everyone out). |

### 7.2 Server identity

On first connection the app fetches `discovery`, records the server's `server_id` (a stable random id set at install) and
the TLS identity, and shows the server name and address for the user to confirm. Tokens, cache and device keys are scoped to
that `server_id`. If the id or the TLS identity changes unexpectedly, the app stops, explains, and requires an explicit
confirmation; it never sends an existing token to a server with a different `server_id`.

| ID | Requirement |
|---|---|
| NXS-SEC-02 | **must** Credentials and cache are bound to a `server_id`; a change of server identity blocks automatic use of credentials and needs explicit user confirmation. |

### 7.3 Hygiene

Only the host the user added (and hosts it explicitly links through `open_external` after confirmation) is contacted. No
third-party analytics, fonts, image hosts or CDN calls. Timeouts on connect, request and total, and a maximum response size
per endpoint. HTTP caching headers: authenticated responses are `Cache-Control: private, no-store` except immutable compiled
pages, which are `private` and keyed by revision. HSTS on the server.

## 8. Input and format safety

Everything from the server is untrusted input, including the compiled page of a plugin the server trusts.

| ID | Requirement |
|---|---|
| NXS-SEC-16 | **must** Decoders enforce hard limits: response size per endpoint, JSON depth (16), node count (2,000), string length (4 KiB), list page size (200), compiled page size (1 MiB). Exceeding any limit rejects the whole document. |
| NXS-SEC-45 | **must** Strict decoding: unknown fields are ignored only where the schema says they are optional; unknown required features, duplicate keys, wrong types and invalid UTF-8 are errors. Enumerations are closed. |
| NXS-SEC-46 | **must** Parsers and renderers contain no `unsafe` (or each use is reviewed and documented) and are fuzzed in CI; panics are caught at the page boundary and become a page error, never an app crash. |
| NXS-SEC-47 | **must** Text from data is displayed as text. No HTML, Markdown with links, or rich text in v1, so there is no markup injection. Control and bidirectional override characters are stripped or rendered visibly in identifiers and URLs. |
| NXS-SEC-48 | **must** Image decoding uses a maintained memory-safe decoder with dimension and byte limits; unsupported or oversized images show a placeholder. |
| NXS-SEC-49 | **must** Numbers use the server-provided exact decimal representation for money and quantities; the client never rounds through floating point for values it displays or sends. |

On the **server**, the page compiler applies the same limits at compile time, rejects unsupported constructs with file and
line, and produces deterministic output so that a revision's page cannot change after it is catalogued.

## 9. Local data protection

### 9.1 What goes where

| Data | Allowed in | Never in |
|---|---|---|
| Refresh token, device private key, cache master key | OS secret store | SQLite, files, preferences, logs, backups |
| Access token | process memory | disk, logs, crash dumps |
| Snapshots and blobs | encrypted SQLite / encrypted files | plain files, logs, clipboard, system caches |
| Server address, account label, settings | preferences/settings file | secrets |

| ID | Requirement |
|---|---|
| NXS-SEC-20 | **must** Credentials and keys live only in the OS secret store, created non-exportable and device-bound where the platform allows (Keychain `ThisDeviceOnly`, Android Keystore, Windows DPAPI/Credential Locker, Secret Service/KWallet on Linux). |
| NXS-SEC-50 | **must** Exclude app data from cloud and device backups (Android `allowBackup=false`/rules, iOS `isExcludedFromBackup` for cache and keys); the user can re-download. |

### 9.2 Encryption at rest

A random 256-bit **master key** is generated at first login and stored in the secret store. A **cache key** is derived from
it (HKDF) with the scope id, so each account and organization has its own key. SQLite uses an encrypted engine (SQLCipher
class, AES-256) keyed from the cache key; blob files are encrypted per file with AEAD (a fresh nonce, the blob reference as
associated data). Deleting a scope deletes its derived key first, then the rows and files.

| ID | Requirement |
|---|---|
| NXS-SEC-21 | **must** Cached data is encrypted at rest with keys held in the secret store and never stored beside the data; scope keys are derived per account and organization. |
| NXS-SEC-51 | **must** If encryption or a protected key store is unavailable on a platform, nothing sensitive is persisted: the app runs without an offline cache and says so. |
| NXS-SEC-52 | **should** Encrypted databases use a KDF/cipher configuration that is versioned in `meta`, so it can be upgraded with a migration. |

### 9.3 Scoping and deletion

| ID | Requirement |
|---|---|
| NXS-SEC-53 | **must** Every cache row carries `(server_id, account_id, organization_id)`; the store API cannot read across scopes. A property test generates random operations and asserts no cross-scope read. |
| NXS-SEC-32 | **must** Sign-out, server removal, account switch and organization switch delete or lock the affected scope as specified in the architecture document, including in-memory copies. Sign-out is reliable: it deletes locally even if the server cannot be reached, and queues the server-side revocation for retry. |
| NXS-SEC-54 | **must** The user can see what is stored (size, pages, age) and clear it. |

### 9.4 Logging, diagnostics and memory

| ID | Requirement |
|---|---|
| NXS-SEC-22 | **must** Logs never contain tokens, keys, passwords, snapshot bodies, record values, full URLs with query strings, or headers other than an allow-list. A central redaction layer is applied and tested with seeded secrets. Logs are local, size-bounded and rotated. |
| NXS-SEC-55 | **must** No analytics or telemetry in v1. A future opt-in telemetry design needs its own review. |
| NXS-SEC-56 | **should** Secret-holding buffers use zeroizing types; crash dumps exclude heap data where the platform allows it. |

## 10. Offline data and lost devices

The server **cannot** erase a device that is offline. The design limits what a thief gets and how long:

1. **Opt-in per page and `max_age`.** A page is cached only if the plugin said so, with an expiry (default 24 hours, ceiling
   7 days; the server and the organization may lower it, never raise it above the ceiling).
2. **Sensitivity.** `restricted` pages need a hardware-backed, unlock-bound key; otherwise they are not persisted.
3. **Key release.** With app lock on, the cache key is released only after local authentication, and is dropped after the
   idle timeout.
4. **Expiry is enforced locally** by time-to-live plus a monotonic check, and expired snapshots are deleted on next start
   and on a schedule while running.
5. **Remote revocation** takes effect on the next online contact: the refresh fails, the app locks the scope, and (policy
   default) wipes the cache. An administrator can also set `wipe_on_revoke`, which the app applies when it learns of
   revocation.
6. **User tools.** "Clear offline data" and "Sign out and remove data" are always visible.
7. **Be honest.** The documentation and settings page say that data already downloaded to an offline device cannot be
   erased remotely.

| ID | Requirement |
|---|---|
| NXS-SEC-31 | **must** A locked scope shows no cached content; unlocking needs successful re-authentication. |
| NXS-SEC-33 | **must** `restricted` data is persisted only under an unlock-bound key; otherwise it is held in memory only. |
| NXS-SEC-57 | **must** Expired snapshots are never shown as current and are deleted. |
| NXS-SEC-58 | **should** An organization setting can disable offline caching entirely, or cap `max_age` lower than a plugin asks. |
| NXS-SEC-26 | **must** `not_modified` is returned only after the server has re-authenticated and re-authorized the request; ETags are scoped to the identity so they cannot reveal whether a record changed to someone without access. |
| NXS-SEC-59 | **must** After a `denied` or `not_found` for a page, the client removes its cached snapshots for that page. |

## 11. Client and platform hardening

### 11.1 Rendering

No web view in the app. Links are not rendered as active from data. `open_external` accepts only `https` (and platform
allow-listed `mailto:`/`tel:`) URLs from a field the plugin declared as a link, shows the destination, and opens in the
system browser after confirmation, with the host displayed in a way that resists lookalike characters (punycode shown).
File opens go through the platform's file-open API from the app-private store with a type allow-list; executables and
scripts are never opened.

| ID | Requirement |
|---|---|
| NXS-SEC-27 | **must** `open_external` accepts only declared link fields with allow-listed schemes, requires user confirmation, and displays the real host. |
| NXS-SEC-60 | **must** Downloaded files are written to the app-private store with sanitized names, a size cap and a type allow-list; they are removed after use or expiry. |

### 11.2 Deep links, intents and QR codes

A deep link or QR code may name a **server** (to add it), or a **page route** (to open it). It may never carry a credential,
trigger a write, or sign anyone in.

- A link to add a server shows the address and requires confirmation; it does not auto-login.
- A page link opens only after authentication and only if the page is in the caller's catalog; parameters are validated by
  the page's typed schema.
- Links to an action ("approve", "delete") open the page and require an explicit user gesture.
- Android: intent filters are exported only for the verified App Link host(s); internal components are not exported; iOS:
  Universal Links with the associated-domains file; desktop: a registered scheme with the same validation.

| ID | Requirement |
|---|---|
| NXS-SEC-25 | **must** Deep links and intents never carry credentials, never run a write, and are validated as untrusted input; a link to add a server needs explicit confirmation. |

### 11.3 Screens, clipboard, notifications

| ID | Requirement |
|---|---|
| NXS-SEC-23 | **should** Pages flagged `restricted` set the platform secure flag (Android `FLAG_SECURE`; iOS hides content in the app switcher; desktop disables screen capture where supported); the app obscures its content in the task switcher when app lock is on. |
| NXS-SEC-61 | **should** Copying from a `restricted` field uses a local-only, expiring clipboard entry where the platform supports it. |
| NXS-SEC-62 | **must** Notifications carry no record content by default (a generic text), configurable by the organization. |

### 11.3a Enrollment, onboarding, device actions and workspaces

Enrollment QR codes and links are deep links (11.2) and follow the same rules. Device actions and catalog groups are
described in [Architecture](architecture.md) sections 4.5, 5.6 and 7.1.

| ID | Requirement |
|---|---|
| NXS-SEC-78 | **must** An enrollment QR code or link carries only an `https` server URL, the `server_id` and a short-lived, single-use enrollment id. It never carries a credential or signs anyone in. The app shows the server and asks for confirmation; a `server_id` that does not match `discovery` stops enrollment. The enrollment id is a hint to the login page; the server checks expiry, single use and `server_id`, and audits its use. |
| NXS-SEC-79 | **must** Managed configuration may set the server address, `server_id`, a pin and stricter policy, never credentials. Values are validated like a typed address. |
| NXS-SEC-80 | **must** Screens shown before login are bundled in the binary. No server-supplied page is rendered before the server identity is confirmed and the person is authenticated. |
| NXS-SEC-81 | **must** `device` actions are a closed set declared in the plugin manifest. Each use needs a user gesture on that action, never runs on page open, in the background or from a deep link, and writes only into the declared input, which the person sees before a separate submit. |
| NXS-SEC-82 | **must** Platform permission prompts use the app's own purpose text. Location is a single reading at the declared precision. Photo metadata (including location) is removed before the image reaches the input. Denial disables the action, never the app. |
| NXS-SEC-83 | **must** Catalog groups (workspaces) are presentation only. A group with no page permitted to the caller is omitted, and choosing a group changes no authorization, organization or cache scope. |

### 11.4 Environment signals

Root, jailbreak, emulator and debugger detection are **signals, not controls**: they can be bypassed by an attacker who
controls the device. The app may show a warning and the server may use a device-integrity attestation (Play Integrity, App
Attest) as one input to a policy for **sensitive organizations**, but no security property in this document depends on
them. Release builds are not debuggable and strip symbols that are not needed.

| ID | Requirement |
|---|---|
| NXS-SEC-35 | **should** Optional platform attestation is a server policy input only; nothing in the model depends on it. |

## 12. Server-side hardening for the Nexus API

| ID | Requirement |
|---|---|
| NXS-SEC-63 | **must** The Nexus API is a separate router with its own body-size caps, timeouts, a deny-by-default list of accepted media types, and `X-Content-Type-Options: nosniff`, `Cache-Control` as in 7.3, and no CORS (native clients do not need it). |
| NXS-SEC-64 | **must** Catalog and page endpoints are filtered from the installed revision and the caller; the compiled artifact's hash is verified on load as the plugin loader does today. |
| NXS-SEC-65 | **must** Compile-time and request-time validation use the same code, so a page that validates cannot dispatch differently. |
| NXS-SEC-66 | **should** Anomaly signals are audited and rate-limited: many devices per person, a refresh storm, many `denied` for hidden pages (enumeration), large exports. |
| NXS-SEC-67 | **must** Disabling Nexus for an organization or role takes effect on the next request and refresh. |
| NXS-SEC-68 | **must** Server settings for Nexus (minimum client version, offline ceilings, device caps, allowed login methods) are organization-overridable only toward **stricter** values than the installation's. |

## 13. Supply chain, build and release

| ID | Requirement |
|---|---|
| NXS-SEC-36 | **must** Dependencies are pinned by `Cargo.lock`, reviewed on change, scanned with `cargo audit` and `cargo-deny` (advisories, licenses, sources) in CI; new crates need a recorded reason; crates with `unsafe` or build scripts are listed and reviewed. |
| NXS-SEC-69 | **must** CI actions are pinned by commit hash; release builds run in clean, ephemeral environments with minimal secrets; release secrets are not available to pull-request builds. |
| NXS-SEC-30 | **must** Release artifacts are code-signed (and notarized where the platform requires); the updater verifies a signature before install and refuses downgrades; update metadata is signed. |
| NXS-SEC-70 | **should** Builds are reproducible or at least attested (SBOM in CycloneDX or SPDX, provenance), published with each release. |
| NXS-SEC-71 | **must** Release builds enable the platform's exploit mitigations (PIE/ASLR, stack protection, `RELRO`, hardened runtime on macOS, ProGuard/R8 minification where relevant, no debug logging). |
| NXS-SEC-72 | **must** Vulnerability disclosure: a `SECURITY.md` in this repository with a contact, supported versions and a response target, matching Aether's. |

## 13a. Themes and responsive pages

Themes and size-class variants are data the server compiles from plugin files. The rules (`NXS-SEC-73` to `NXS-SEC-77`) live in
[Responsive pages and themes](responsive-and-themes.md) section 8 and are part of this register: themes are data only with
numeric clamps and enforced contrast, the trust UI cannot be restyled, theme assets come only from the plugin's own authorized
assets, the size class never leaves the device, and hiding by size is presentation only (it is never a way to withhold data).

## 14. Verification

A release is blocked until the automated items pass and the manual items are reviewed.

### Automated

1. **Authorization matrix** against a real Aether: for each page type, each combination of (anonymous, user without the
   role, user with the role, user in another organization, deactivated user, revoked device, expired token, `aet_` token on
   a Nexus endpoint, Nexus token on a non-Nexus endpoint, cookie only). Expected: only the permitted combination succeeds,
   and refusals are indistinguishable for hidden pages (NXS-SEC-10, 13, 43, 05).
2. **Forged requests**: a request naming another plugin, an unlisted function, a field the user cannot read, a filter on a
   hidden field, a traversal path, an oversized body, a wrong `Idempotency-Key` reuse. Expect refusal and no data change.
3. **Token lifecycle**: rotation, grace window, reuse detection revokes the family, refresh after revocation, refresh with
   a missing proof of possession, refresh below the minimum version.
4. **Conditional reads**: `304` only after authorization; a downgraded user gets `404`/`403` rather than `304`.
5. **Cache**: scope isolation property test; sign-out wipes keys, rows and files; schema migration and newer-schema refusal;
   corrupted database recovers by dropping the cache; expiry deletes.
6. **Logging**: seeded secrets (tokens, record values) never appear in any log, panic message or diagnostics export.
7. **Parser**: fuzzers run in CI for the decoders and the validator, with a stored corpus of limits and malformed inputs;
   a panic in any renderer is caught at the page boundary.
8. **Dependency and license policy**: `cargo audit` and `cargo-deny` clean or with recorded exceptions.
9. **Deep links**: fuzzed link parameters; no link can trigger a write or login. Enrollment: an expired, reused or
   wrong-`server_id` enrollment id never completes or skips a login (`NXS-SEC-78`).
10. **Themes and variants**: out-of-clamp, low-contrast, remote-URL, font and free-text theme values are refused; the trust UI renders identically under a hostile theme (golden images); a variant that declares data or actions fails compile; a size-hidden sensitive field is warned about and a role without read access never receives it (`NXS-SEC-73` to `77`).
11. **Device actions and groups**: a page using an undeclared device kind fails compile; no device action runs without a
    gesture; captured photos carry no location metadata; a caller with no permitted page in a workspace does not see the group
    (`NXS-SEC-81` to `83`).
12. **Derived pages**: for every golden web page in the fixture corpus, the derived page binds only `[[api]]` models and the
    web view's fields, is never cacheable, and a page that cannot be mapped whole is reported as web only (`NXS-SEC-84`).

### Manual, per release

- Review of every new dependency and every `unsafe` block.
- Review of platform manifests: exported components, backup rules, permissions, URL-scheme and associated-domain config.
- Test on a rooted/emulated device that nothing in this document silently depends on integrity signals.
- A lost-device drill: revoke a device while offline, reconnect, confirm lock and wipe; confirm an expired snapshot is not
  shown.
- A fresh review of this document against the code.

## 15. Incident response

| Event | Response |
|---|---|
| Suspected token theft | Revoke the person's devices (or the family) from the web profile or by an administrator; the refresh fails; audit shows the device and addresses. Reuse detection already does this automatically. |
| Compromised plugin page | Remove or upgrade the plugin revision; the catalog stops serving it at once (revision-keyed); clients drop it on the next catalog fetch; cached snapshots are removed on `not_found`. |
| Vulnerability in a client version | Raise the server's minimum client version; refresh and login below it fail; publish a fixed release through the signed update channel. |
| Compromised signing key | Rotate keys, revoke the old one in the update metadata, force updates by the minimum-version setting, publish an advisory. |
| Lost device | The person (or an administrator) revokes it; policy decides whether the next contact wipes data. |

## 16. Residual risks and decisions

| Risk | Acceptance and mitigation |
|---|---|
| A device compromised by root-level malware can read process memory and keystore use | Out of scope for guarantees; limited by short access token life, device revocation, hardware-backed keys, and no long-lived plaintext data. |
| Offline snapshots cannot be erased remotely | Opt-in, expiry, encryption, unlock-bound keys, app lock; documented honestly. |
| Plugin authors are trusted to label `sensitivity` correctly | The server and the organization can force stricter policy (disable offline caching, lower `max_age`); the default is no caching. |
| Slint's accessibility and platform integration may be weaker than native toolkits | Tracked as an architecture spike with an accessibility acceptance bar; the engine does not depend on Slint. |
| Pinning can lock users out | Offered as managed configuration with a rotation plan, not a default. |

### Decisions to confirm

| # | Decision | Recommendation |
|---|---|---|
| S1 | Refresh token idle / absolute lifetime | 30 / 90 days, organization may shorten. |
| S2 | Wipe cache on revocation by default | Yes. |
| S3 | Offline `max_age` default and ceiling | 24 hours, ceiling 7 days. |
| S4 | Require app lock for `restricted` pages | Yes, enforce when the platform provides it. |
| S5 | Device attestation | Optional server policy input, not a requirement. |
| S6 | Custom URL scheme redirect on mobile | Only as a fallback where claimed links are unavailable. |
| S7 | Should an `aet_` API token be allowed to bootstrap a headless Nexus client | No; use the device-code flow so there is an interactive, MFA-capable approval. |
