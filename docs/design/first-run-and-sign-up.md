---
title: "First run, sign-up and custom builds"
status: proposal
---

# First run, sign-up and custom builds

**Status: the first run (section 2) and sign-up (section 3) are built; shops are a proposal.** Screens: https://claude.ai/artifact/HVNcsmXmsR9x8iDqpLjnpy
(pages "First run", "Sign-up settings", "Shops" and "Custom builds").

## 1. Goals

- A new person gets in without knowing what a server is.
- The same app works with Aether open source and Aether Enterprise. It never asks which one it is talking to.
- Sign-up is a feature of Aether, set by the administrator, in both editions.
- Anyone can build their own version of the app with their own server, look and words, without changing Aether and without
  running code of their own on the setup screens.

## 2. First run

1. **Welcome.** Create account, Log in, and optionally Browse shops first.
2. **Create account or log in**, on the server's own page in the browser. The app never sees the password (NXS-SEC-06).
3. **What would you like to do first?** Up to three choices, described below.
4. **Home.**

The server comes with the build, so there is no address to type and no "is this your server?" step for it. A person who needs
another server opens the menu at the top right: Change server, Scan a code, About. Only then do they see an address. A server
that did not come with the build is always confirmed first (NXS-SEC-02). When a different server is in use, the welcome screen
says so.

The published MyAether points to the hosted Aether Enterprise.

### 2.1 What people can choose

We do not ask "are you a client, an owner or a customer?". One person can be all three, in different places. Being an owner or a
client describes a person *in one business*, not the person. So we ask what they want to do first:

| Choice | What happens | What they become |
|---|---|---|
| Shop and browse | Opens the shops | A person with an account, in no business |
| Run a business | Name, kind of business, suggested apps | Owner of a new organization |
| Join with an invitation | Accept an invitation, type a code, or scan one | Whatever the invitation says: staff with a role, or a client |

Nothing is final. The other choices stay in the profile menu, and each business becomes another entry in the profile switcher.

A person never picks "staff" or "client" for themselves, because that would be choosing their own access. The invitation
decides it. Clients use the outside-user roles Aether already has (a role name ending in `.portal`).

## 3. Sign-up in Aether

New, for both editions. The setting lives in Aether's web settings and covers the web and MyAether.

| Setting | Values | Default |
|---|---|---|
| Who can create an account | nobody, invited people, anyone after approval, anyone | nobody |
| What new people can choose | shop, join, run a business | join |
| Confirm the email address | on, off | on |
| Limit repeated sign-ups | on, off | on |

The default is "nobody", so updating a server never opens it to strangers.

### 3.1 The two editions

| | Open source | Enterprise |
|---|---|---|
| Organizations | One | Many |
| Who sets it | The organization's administrator | The platform's administrator |
| A new account | Becomes a member of the one organization, with no role | Belongs to no organization until it creates or joins one |
| Run a business | Not available: it would need a second organization | Creates an organization |
| Join | Adds a role in the one organization | Adds the person to the inviting organization |
| Shop | The organization's own shop | Shops of every organization that publishes one |

The person in open source who wants to sell can be invited as a seller if the shop plugin offers such a role.

### 3.2 How the app knows what to show

The server's public `discovery` answer gains what it offers. The app shows only that:

```json
"sign_up": { "mode": "open", "choices": ["shop", "join", "business"], "guest_shops": true }
```

- `mode`: `off`, `invited`, `approval` or `open`. With `off`, the welcome screen has no Create account button.
- `choices`: a closed list. The app ignores a name it does not know.
- A server without `sign_up` counts as `off`, so older servers keep working.
- These are hints for drawing. The server checks the setting again on every request (NXS-SEC-10).

There is no "edition" field. The app must not behave differently by edition, only by what the server offers.

**Built 2026-12-19**, and changed on the way: the app no longer knows what "a business" is. `choices` in discovery only says
whether the menu shows *Join or start something*. Once signed in, `GET /api/nexus/v1/start` sends the cards (words, icon,
what each does) and `GET …/start/ways/{id}` the questions, made of the server's settings and its plugins' `[setup]`. The app draws
them (`crates/nexus_ui_common/src/steps.rs`, `ui/start.slint`), leaves out kinds it does not know, and sends the answers back.
Icons are drawn only when they are plain shapes of at most 32 KB. Shops are not offered yet. The contract is
described in Aether's `docs/architecture/sign_up.md`.

### 3.3 Rules the server must keep

- The answer to a sign-up never reveals whether an email already has an account.
- Limits per address and per network. Codes expire, work once, and allow few attempts.
- A new account has no role. Creating an organization makes the person owner of that organization only.
- The number of organizations one person can create is limited and set by the platform's administrator.
- An invitation has an expiry, works once, and is tied to an email address when one was given.
- The apps suggested for a kind of business come from the server's own list, never from the request.
- People can delete their account from the app. App stores require this of apps that offer sign-up.

## 4. Shops

The shop is a plugin (Bazaar). It is a placeholder today, so this needs its own design. What this document fixes:

- Products, orders and stock belong to the selling organization. A shared list across organizations holds only what a shop
  chose to publish, never its private data.
- Selling is an app inside a business. Buying needs only an account.
- **Browse shops first** means reading public products before signing in. Today every page needs a sign-in (NXS-SEC-80), so
  guest browsing needs a narrow exception: public shop pages only, only on a confirmed or built-in server, read only. Buying,
  saving and messaging ask the person to sign in. Until that rule is reviewed, the link stays hidden.
- A public marketplace also needs rules for reporting products, blocking sellers, refunds and payouts.

## 5. Who controls which screen

| Moment | Decided by | Why |
|---|---|---|
| Welcome and server screens | The **build**, from a setup file | Before sign-in nobody is verified yet, so a server must not be able to draw here |
| Sign-up and log-in pages | The **server**, in the browser | Passwords stay out of the app |
| "What first?" and the questions after it | The **server**, as normal app pages | The person is signed in, so questions can change without a new app release |
| Home cards and pages | **Plugins**, through the server | As in the page format |

## 6. Custom builds

Nexus already turns `setup_screen/setup.xml` into the setup screens while building. This extends that file. A builder edits a
folder, builds, and gets their own app. Aether itself is untouched.

```text
my_clinic/
  nexus.toml      server, app name, app id
  setup.xml       look, words and buttons
  logo.svg
```

```toml
# nexus.toml
[app]
name = "Bakau Clinic"
id = "gm.bakauclinic.app"

[server]
address = "https://aether.bakauclinic.example"
change = false            # false removes "Change server"

[ui]
setup_screen = "."
```

```xml
<!-- setup.xml -->
<setup version="2">
  <theme background="#15131c" text="#f2f0f7" primary="#ffb27a" on_primary="#2a1505" panel="#2a2538" radius="6"/>
  <logo src="logo.svg"/>
  <welcome layout="picture" picture="logo" title="Bakau Clinic" text="Book a visit and see your results.">
    <button action="sign_up" label="Create account" style="primary"/>
    <button action="sign_in" label="Log in"/>
  </welcome>
</setup>
```

### 6.1 Rules

The file describes; it never runs.

- **No code.** No scripts, expressions, HTML, CSS, web views or Slint source. There is no element that could hold them.
- **Closed lists.** Unknown elements, attributes, layouts or actions stop the build with file and line.
- **Layouts:** `picture`, `center`, `split`. The app turns `picture` into side by side on a wide window.
- **Actions:** `sign_up`, `sign_in`, `browse_shops`, `change_server`, `scan`, `about`.
- **Limits:** at most 4 buttons, title 40 characters, text 120, images up to 512 KB from the same folder. No web addresses for
  images.
- `sign_in` must be present. Without it nobody could get in.
- Text and background colours must be readable together (4.5 to 1), or the build stops.
- The server check, the sign-in code and security warnings cannot be restyled or removed (NXS-SEC-74).
- A button also needs the server to offer the action. `sign_up` is hidden when the server has sign-up off.
- Nothing is read from this file when the app runs, so changing files on a phone cannot change these screens.

**Built 2026-12-19** (`crates/nexus_ui_common/src/setup.rs`), with these details added:

- `<theme>` takes an optional `link` colour (default: `primary`). Quieter text and lines are worked out from `text` and
  `background`. `radius` goes up to 32. `on_primary` on `primary`, and `link` on `background`, must be readable too.
- `<welcome>` takes an optional `align`: `center` (default), or `bottom` for a picture that stands on the edge of the panel.
- A button's `style` is `plain` (default), `primary` or `link`. A label has at most 30 characters. If no shown button is
  `primary`, the `sign_in` button is.
- `center` has no panel: the picture stands above the words at every width. `split` is `picture` with a lower picture on a phone.
- `<logo>` may be left out; the app's own logo is used.
- `sign_up`, `browse_shops` and `scan` are accepted, and their buttons stay hidden until those parts are built.
- The menu keeps About in every build, because Slint's licence requires its credit to be reachable.
- `[app] id` names the desktop app's data folder and keychain entries. Android takes its id and name from
  `apps/mobile/Cargo.toml`; the build stops when they differ from `[app]`.
- `change = false` also stops a `config.toml` on the device from naming another server.

Someone can still change the source code and build that. It is their app, with their app id and signing key. It gets no extra
access: the server treats every app as untrusted (NXS-SEC-10, NXS-SEC-11). It cannot update or replace the official app, which
has a different signature. A custom build should use its own name and logo.

## 7. Acceptance criteria

- With the published build, a new person reaches Home without seeing a server address.
- The same app file signs up against an open source server and an Enterprise server, and shows the right choices on each.
- With sign-up off, neither the web nor the app can create an account, including by calling the server directly.
- An updated server has sign-up off until an administrator turns it on.
- A person who owns one business and is a client of another sees both in the profile switcher, with the right access in each.
- Each rule in 6.1 has a test file that fails the build.
