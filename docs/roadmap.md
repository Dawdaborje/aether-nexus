---
title: "Aether Nexus roadmap"
status: proposal
---

# Aether Nexus roadmap

What is built, what comes next, and how it lines up with Aether's releases (`docs/roadmap/road_to_1_0.md` in the Aether repository).
There are no dates: a step is finished when its *done when* is true.

## Built

| Part | Notes |
|---|---|
| Sign-in through the browser or with a code on another device; list and revoke devices | The app never sees the password |
| Profiles: several servers and accounts, switch, rename, sign out of one | Not tried on a phone yet |
| Welcome screen and new layout; custom builds through `nexus.toml` and `setup.xml` | Not tried on a phone yet |
| Sign-up, and the setup questions plugins ask (the *setup contract*) | Not tried on a phone yet; Aether's side needs a security review before it is turned on |
| List pages, a menu of the pages a person may open, search | The only page type so far |
| Offline reads | In memory only, gone when the app closes |

## The order

| With Aether | Nexus adds | Done when |
|---|---|---|
| 0.6.0 | **Real pages**, then **themes from the server**, then **home cards** (below) | Leave, expenses, payslips and attendance open, and a leave request is sent from a phone |
| 0.7.0 | Approvals and Calendar pages; open a printed document; signed desktop and Android packages | Somebody who is not a developer installs the app and approves a request |
| 0.8.0 | Encrypted offline reads; notifications on the phone; **scan to connect**; the preview shown before *Confirm* | Pages open in flight mode, and signing a device out removes them |
| 0.9.0 | Chat (its own design first); a pilot group uses the app every day | Four weeks of daily use, with the answers to gates A and B written down in [Architecture](design/architecture.md#132-decision-gates) |
| 1.0.0 | Nothing new: page format frozen, accessibility checked, outside security review, old servers still work | An app from 0.9 works with a 1.0 server, and the other way round |
| After 1.0 | Shops, iPhone, writing while offline, servers on a plain IP address | |

Real pages come first because most pages answer "update the app" today. Themes and cards only dress up pages that open.

## Next: step 6

### 6a. Real pages

Files: `nexus_ui_common/src/lib.rs`, new `ui/widgets.slint`.

- Draw forms, text fields, checkboxes, choices, buttons, record details, sections and empty states, and connect them to the engine's existing `invoke`.
- Add each one to the app's supported list only when it is drawn.

Done when leave, expenses, payslips and attendance all open, and a leave request can be sent from the phone.

### 6b. Themes from the server

Files: `core_api/src/nexus_api.rs`, new `core_api/src/nexus_theme.rs`, `nexus_protocol`, `nexus_client`, `nexus_engine`, `ui/theme.slint`.

- New `GET /api/nexus/v1/theme`, for a signed-in person. It turns `organization_theme` into plain colours, sizes, product name and logo address, with an ETag.
- The server refuses values out of range and colour pairs that are hard to read. The app then uses its built-in look.
- The logo comes from the theme plugin's own `assets/`, through the server, with size limits. Never from another website.
- The app keeps the last theme and logo per profile, so a profile opens in its own colours and the switcher shows its logo.
- Colours and logo first. Fonts, per-size rules and icon sets from [Responsive pages and themes](design/responsive-and-themes.md) come later.

Tests: each of the existing `ae_themes` gives a valid app theme or a clear refusal; a bad theme falls back; setup and the server check look the same under every theme.

### 6c. Home cards and shortcuts from plugins

Files: `nexus_page_schema/src/model.rs`, the server's page checker, `core_api/src/nexus_catalog.rs`, `nexus_protocol`, fixtures, `ui/home.slint`, `hrms/hr_attendance/nexus_pages/`.

- A card is a small app page marked as a home card. It reuses the page rules, roles, data and actions, so there is no second format to secure.
- Pages gain `icon`, `priority` and `home_card`. The page list passes them on.
- The plugin chooses a card's content and button. The app draws it with the theme and limits its size, the number of items and the number of cards (6).
- Each card loads on its own. One that fails shows its own message and leaves the rest of Home alone.
- First card: the employee card with clock-in, from `hr_attendance` (a minor version bump, with the workspace version and `CHANGELOG.md`).
- The page format refuses unknown fields, so the app and server must learn the new ones before any plugin uses them.

Tests: a card is hidden without the role; too many or too large cards are refused; same fixtures pass in Nexus, `aether/` and `enterprise/`.

## Later: scan to connect

- First, one small test on the Android phone: show the camera inside the app and read a QR code. Slint has no camera view, so this is the riskiest part of the plan.
- Server: "Connect a phone" on the web profile page makes a QR code holding the address, the server id and a one-time id that expires after 15 minutes. It never holds a password or signs anyone in (NXS-SEC-78).
- App: show the scan tab first when a camera is available. After a scan, the server check still appears.
- If the test fails: the phone's own camera app reads the code and opens MyAether.

## Open questions

1. **Pilot.** The design asks for a four-week desktop pilot before the phone app. Both were built together, so the pilot now sits in 0.9.0.
   Gate A (screen reader, text input, scrolling on a cheap phone) has no recorded answer yet. Test it during step 6a, while changing course is cheap.
2. **iPhone.** Nothing is packaged for it. It waits until after 1.0 unless a customer needs it.
