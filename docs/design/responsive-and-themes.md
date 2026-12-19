---
title: "Aether Nexus: responsive pages and themes for small screens"
status: proposal
---

# Responsive pages and themes for small screens

**Status: proposal.** Themes are the next step ([roadmap](../roadmap.md), 6b). This document answers two questions: how a plugin writes **one page that works on a phone, a tablet
and a desktop window**, and how a **theme plugin** styles Nexus for small screens. It changes one earlier decision
(section 2) and adds requirements `NXS-SEC-73` to `NXS-SEC-77` to [Security](security.md). Read it with
[Architecture](architecture.md) (page model, section 5) and [Desktop and mobile clients](desktop-mobile-clients.md).

Aether facts below (**today**) come from `docs/architecture/themes.md` in the Aether repository.

## 1. Recommendations in one list

1. **Responsive by window width, not by device.** Pages adapt to three **size classes** of the window: `compact`, `medium`,
   `expanded`. A phone is usually compact, a tablet portrait or a split window is medium, a tablet landscape or a desktop
   window is expanded, but a desktop window dragged narrow is compact too, and a foldable changes class when it unfolds.
2. **One page file, adaptive by default.** Widgets that have an obvious small-screen form (lists, forms, detail views,
   master-detail) adapt on their own. Authors add hints (`priority`, `show_from`), not separate layouts.
3. **Overrides are a closed syntax, never logic.** Size-prefixed attribute values (`columns="1 medium:2 expanded:3"`) and, for
   rare structural changes, a `<responsive>` block with `<compact>`, `<medium>`, `<expanded>` subtrees. No expressions, no
   scripting, no new data or actions inside a variant.
4. **Stop splitting pages by directory.** Replace `mobile_pages/` and `desk_pages/` with one `nexus_pages/` directory and an
   optional `targets` attribute (default both). Different pages for different binaries stay possible but explicit.
5. **One theme plugin for web and native.** The existing `theme.json` gains an optional `nexus` section with per-size-class
   token overrides and navigation style. A second "mobile theme" plugin is not needed and would drift.
6. **The shell is the binary's, the content is the page's.** Navigation chrome (bottom tabs, rail, sidebar) is chosen by
   the app and the size class, from the catalog. Plugins never draw navigation.
7. **Hiding is presentation, not protection.** Content hidden at a size class is still delivered. To withhold data, use
   roles and field rules (section 8).

## 2. Change to an earlier decision

The client design proposed `mobile_pages/` and `desk_pages/`, one directory per binary, "do not duplicate a page
implicitly". With size classes that split is the wrong axis: both binaries can show every class, and a tablet is the
**mobile binary at medium or expanded width**. Keeping two directories would push every plugin author to write and maintain
the same page twice, and the copies would drift.

| Before | After |
|---|---|
| `mobile_pages/`, `desk_pages/` | one `nexus_pages/` directory |
| target implied by directory | `targets="desktop mobile"` attribute, default **both** |
| phone and tablet are one "mobile" layout | phone, tablet and a narrow desktop window are classes of one page |

A plugin that genuinely needs a different page per binary writes two files with the **same `id`** and different
`targets`; the compiler requires that for every target there is at most one page per `id` and per `route`.

Since nothing is built, this costs nothing to change now.

```text
<plugin>/
├── pages/            # existing web pages, unchanged
└── nexus_pages/      # Nexus pages, adaptive; optional `targets` per page
```

## 3. Size classes

The size class is computed by the client from the **window's logical width** (density-independent pixels, `dp`), and
recomputed on every resize, rotation, fold, split-screen or window change.

| Class | Width | Typical |
|---|---|---|
| `compact` | under 600 dp | phone, narrow window, split-screen half |
| `medium` | 600 to 839 dp | tablet portrait, small window, unfolded foldable |
| `expanded` | 840 dp and over | tablet landscape, desktop window |

Rules:

- **Hysteresis.** Switching class happens only after the width has crossed the boundary by 20 dp, so dragging a window edge
  does not flicker.
- **Mobile first.** A value written for a class applies to that class and every larger one until a larger class overrides it.
- **Width only in v1.** A height class (a phone in landscape is short) is a later addition; the schema reserves it.
- **Input is not a class.** Touch versus mouse changes control sizes through theme tokens (`min_target`, section 6), never
  through the page.
- The size class stays on the device. It is **not** sent to the server (`NXS-SEC-76`), so the server and the catalog cannot be
  used to fingerprint the window.

These names deliberately differ from Aether's web breakpoints (`sm`, `md`, `lg`, `xl` on the web layout blocks, **today**): a
web breakpoint is CSS pixels in a browser, a Nexus class is dp in a native window, and sharing names would imply they match.

## 4. Writing responsive pages

### 4.1 Adaptive widgets (no extra markup)

These change form with the class by themselves. The author supplies content and hints.

| Widget | `compact` | `medium` | `expanded` | Hints |
|---|---|---|---|---|
| `list` | cards: one record per card, the top `priority` columns shown, others behind "details" | table, columns up to `priority 2` | full table, all columns | `presentation="auto"` (default), `table`, `cards`; per column `priority="1"` to `3`, `show_from="medium"` |
| `form` | one column, labels above | two columns where fields are `short` | two or three columns, labels left optional | per field `span="full"`, `size="short"` |
| `record_detail` | sections stacked, label above value | label and value side by side | same, wider | per section `collapsible_below="medium"` |
| `master_detail` (new) | list screen, then detail screen (push navigation) | list and detail side by side | list and detail side by side, wider | `list_width` (dp or percent of the window, 20% to 60%), `detail_empty` |
| `grid` (new) | `columns` as given | | | `columns="1 medium:2 expanded:3"` or `min_item_width="240dp"` (auto-fit) |
| `section` (new) | collapsible if `collapsible_below` says so | | | `title`, `collapsible_below`, `open="true"` |
| `row` | wraps to a column when it does not fit, per `wrap` | | | `wrap="true"` |

`list` is where most pages gain: a plugin author lists columns once, orders them by `priority`, and gets a table on a desktop
and cards on a phone without writing both. `master_detail` replaces the web app's `<view type="list" open=… pane="true"/>`
(**today**) with the same idea: beside on wide windows, replace on narrow ones.

Added widget ids: `grid`, `master_detail`, `section`. They join the catalog in [Architecture](architecture.md) section 5.3 and
need the same schema, accessibility notes and golden fixtures before they ship.

### 4.2 Size-prefixed attribute values

Attributes that a widget's schema marks `responsive` accept a list: a base value, then `size:value` pairs in ascending order.

```xml
<grid columns="1 medium:2 expanded:3" gap="16dp medium:24dp">
```

Grammar: `value (SP size ":" value)*`, where `size` is `compact`, `medium` or `expanded`, sizes are strictly ascending, the first
value has no prefix and applies to `compact`, and every value is valid for that attribute's type. Anything else (an unknown
size, a repeated size, a prefix on an attribute not marked `responsive`, a value out of range) fails the compile with file and
line. There is no arithmetic, no percentage of a computed value and no reference to another value.

### 4.3 Structural variants

When the shape differs and an adaptive widget cannot express it, use `<responsive>`:

```xml
<responsive>
  <compact>
    <column>
      <record_detail data="contract" fields="number,customer,status"/>
      <button id="approve_c" action="approve" label="Approve"/>
    </column>
  </compact>
  <expanded>
    <row>
      <record_detail data="contract" fields="number,customer,status,terms,notes" span="2"/>
      <column>
        <button id="approve_e" action="approve" label="Approve"/>
        <list data="history" presentation="table"/>
      </column>
    </row>
  </expanded>
</responsive>
```

- `compact` is required; a missing `medium` uses `compact`, a missing `expanded` uses `medium` (mobile first).
- A variant is a **subtree of widgets**. It may **not** declare `<data>`, `<action>`, or capabilities. It may only
  **reference** data sources and actions the page declares once at its top level. This keeps authorization, caching and
  offline behavior independent of the window.
- Limits: at most 4 `<responsive>` blocks per page, not nested more than 2 deep; the node and size limits of
  [Architecture](architecture.md) section 5.3 count **all** variants together.
- Every variant is validated separately. `requires_widgets` is the **union** over all variants.
- State survives a class change: inputs with the **same `id`** in two variants keep their value, focus and scroll. Inputs must
  carry an `id` inside a `<responsive>`; the compiler refuses an input without one.

### 4.4 Compiled form

The server keeps every variant in the JSON and the **client chooses**, so a resize needs no request:

```json
{
  "root": {
    "widget": "responsive",
    "variants": {
      "compact":  {"widget": "column", "children": [ ... ]},
      "expanded": {"widget": "row",    "children": [ ... ]}
    }
  },
  "grid_example": {"widget": "grid", "columns": {"base": 1, "medium": 2, "expanded": 3}}
}
```

Responsive attributes compile to `{"base": v, "medium": v2, ...}` objects, so the client never parses the author's string.

### 4.5 Navigation and where a page appears

Pages carry navigation hints; they do not draw navigation.

```xml
<nexus-page schema="1" id="contracts.list" title="Contracts" route="/contracts"
            nav_group="Sales" nav_priority="1" icon="file-text">
```

The shell, chosen by the **binary** and the **class**, decides how to show them:

| Class | Mobile app | Desktop app |
|---|---|---|
| `compact` | bottom tab bar (the four highest `nav_priority`, then "More"); drawer for the rest | drawer |
| `medium` | navigation rail | rail |
| `expanded` | sidebar | sidebar |

Pages are still reachable from the catalog list and search even when not on a tab. Plugins cannot place, hide or restyle
shell elements.

## 5. Worked example

```xml
<nexus-page schema="1" id="contracts.list" title="Contracts" route="/contracts"
            nav_group="Sales" nav_priority="1" icon="file-text">
  <data id="rows" kind="record" model="contract"
        fields="number,customer,status,amount,owner" page_size="50"/>
  <master_detail list_width="40%">
    <list data="rows" presentation="auto" open="contracts.detail">
      <column field="number"   label="Number"   priority="1"/>
      <column field="customer" label="Customer" priority="1"/>
      <column field="status"   label="Status"   priority="2"/>
      <column field="amount"   label="Amount"   priority="2" show_from="medium"/>
      <column field="owner"    label="Owner"    priority="3" show_from="expanded"/>
    </list>
  </master_detail>
</nexus-page>
```

On a phone this is a list of cards (number, customer, status), a tap pushes the detail page. On a tablet in portrait it is a
table with amount, still pushing the detail. On a desktop or landscape tablet it is a table plus a detail pane. The author
wrote it once.

## 6. Themes for small screens

### 6.1 One theme plugin, an optional `nexus` section

A web theme plugin (**today**) ships `theme.json` with `light`/`dark` colours, `radius`, `shape`, `type`, `density`, icons,
`branding`, `elevation`, `motion`, `focus`, `apps`, plus web-only items (`css`, `layout`, `nav`, `error_pages`, screens).
Nexus consumes the **same file**, ignores what cannot apply, and reads a new `nexus` section for what is specific to native
and to size.

```json
{
  "name": "sea",
  "light": { "...": "..." }, "dark": { "...": "..." },
  "radius": "0.5rem",
  "type": { "scale": { "base": "1rem" } },
  "nexus": {
    "schema": 1,
    "size_classes": {
      "compact":  { "density": "comfortable", "gutter": "16dp", "min_target": "48dp",
                    "type": { "scale": { "base": "1rem", "4xl": "2rem" } } },
      "medium":   { "gutter": "24dp", "min_target": "44dp" },
      "expanded": { "density": "compact", "gutter": "32dp", "min_target": "36dp",
                    "content_max_width": "1200dp" }
    },
    "nav": { "compact": "tabs", "medium": "rail", "expanded": "sidebar" }
  }
}
```

| Key | Meaning |
|---|---|
| `size_classes.<class>` | per-class overrides, applied on top of the base theme, mobile first (a class inherits the smaller one) |
| `density` | `compact`, `comfortable`, `spacious`: the spacing scale |
| `gutter` | page edge margin |
| `min_target` | minimum size of a tappable control; the platform raises it for touch if the theme sets less |
| `content_max_width` | width at which content stops growing and centers |
| `type` | the same `scale` and `roles` as the web theme, size classes may override sizes |
| `shape` | corner radii, may be overridden per class (larger radii on compact, for example) |
| `nav` | navigation style per class, a **closed set**: `tabs` or `drawer` (compact), `rail` or `drawer` (medium), `sidebar` or `rail` (expanded). Anything else is refused. |

Colours are the same in every class; light and dark follow the operating system's mode (or the person's setting in the app).

### 6.2 What carries over from web themes

| Web theme item (**today**) | In Nexus |
|---|---|
| `light`, `dark` colour tokens | **yes.** Compiled to sRGB by the server (gamut-mapped from OKLCH), so the client holds no colour-space code. |
| `radius`, `shape` | yes (`%` values are refused, native has no percentage radii) |
| `type` scale and roles | yes: size, weight, line height, tracking, case. `family` maps to the platform's system fonts in v1 |
| `font_sans`, `font_mono`, `font_heading` | **system stacks only in v1.** Bundled fonts need a signed-asset and font-parsing review (`NXS-SEC-75`) and come later. |
| `density` | yes, per class |
| `icons` (SVG sprite) | yes. The web sprite is already restricted to simple shapes without `use`, `style`, gradients or `url()`, which a native renderer can draw safely. |
| `branding` (logo, product name) | yes, but the logo comes only from the plugin's own `assets/` through the authorized asset endpoint, never an `https://` URL (no tracking host, `NXS-SEC-75`) |
| `elevation`, `motion`, `focus` | yes, as far as Slint can draw them; reduced-motion from the OS always wins |
| `apps` per-app colours | yes |
| `field`, `table` styles | partly: `field.style`, `table.rows` and `table.header` map to widget variants |
| chart colours `--chart-1..8` | yes, as tokens |
| `css`, `layout`, `layouts/`, regions, blocks, `nav` (web hrefs), `error_pages`, `screens/` | **no.** They describe the web DOM. Native login is in the system browser, and error pages are the app's own. |

### 6.3 Delivery

The server compiles the active organization theme into a **native theme artifact** (`theme.nexus.json`, versioned, with an
ETag) once per theme revision and serves it at `GET /api/nexus/v1/theme`. The client applies it after login, before the first
page renders, and caches it in the scope like any non-sensitive page artifact. Before login, and for an organization with no
theme, the app uses its **built-in default** (Carbon-like, matching Aether's built-in default theme).

Compile-time checks (the web loader's rules apply, plus):

- Every value parses as a number, length (`dp`, `rem`, `px`) or enumerated word. Free text is never accepted into a token.
- **Clamps**: body text 12 to 20 dp, any text step 10 to 64 dp, `min_target` 24 to 64 dp (and at least 44 dp when the platform
  reports touch), radii 0 to 48 dp, `gutter` 0 to 64 dp, `content_max_width` 480 to 2400 dp.
- Contrast: foreground/background pairs the app relies on (text on background, text on primary, text on card, focus ring) must
  meet WCAG AA (4.5:1 text, 3:1 large text and focus). A failing pair **refuses the theme** in native, where the web only
  reports it. A theme that fails here still works on the web, and Nexus falls back to the built-in default with a note in the
  plugin's load problems.
- Size limits: the artifact at most 256 KB; the icon sprite as on the web (256 KB, 500 icons).

### 6.4 In the client

The artifact becomes a Slint global (`Theme`: colours, radii, spacing, type roles) updated at runtime, plus a `Responsive` global
with the current class. Components read both and nothing else, so a theme or class change is a property change, not a rebuild.
A change of theme revision arrives the same way as on the web (**today**, the `plugins.changed` event refreshes the theme).

### 6.5 What a theme may not do

A theme changes **appearance**, not behavior, and not the parts the user relies on to stay safe:

- It cannot restyle or hide the **trust UI**: the server-identity warning, the app lock and sign-in prompts, the confirmation
  before `open_external`, destructive-action confirmations, the offline/stale indicator, the "restricted" screen cover. These use
  a fixed, non-themable style with enforced contrast (`NXS-SEC-74`).
- It cannot change navigation structure, only its style from the closed set above.
- It cannot ship code, CSS, fonts (v1) or remote assets.

## 7. Architecture and protocol changes

| Document | Change |
|---|---|
| [Architecture](architecture.md) section 3 | add the `Responsive` and `Theme` globals to `nexus_ui_common`; `nexus_page_schema` gains size-class types, the `responsive` widget, and the three layout widgets |
| section 5 | the page JSON has `variants` and responsive-attribute objects; widget catalog adds `grid`, `master_detail`, `section`; limits count all variants |
| section 7 | new `GET /api/nexus/v1/theme` (immutable per revision, `ETag`, `Cache-Control: private`) |
| section 8 | the Aether compiler also compiles `nexus_pages/` and the theme's `nexus` section; same fixture corpus |
| [Client design](desktop-mobile-clients.md) | directories and open decision 1 updated to `nexus_pages/` and `targets`; acceptance criteria below |

New fixtures: for each adaptive widget and each class, golden renders at 360, 600, 840 and 1280 dp, and a test that crosses each
boundary while resizing without losing input state.

## 8. Security notes

| ID | Requirement |
|---|---|
| NXS-SEC-73 | **must** Themes and responsive attributes are **data only**: closed schema, typed values, numeric clamps (6.3), no CSS, scripts, expressions or free text in tokens. A value outside its clamp refuses the theme or page at compile time. |
| NXS-SEC-74 | **must** Trust-critical UI (server identity warning, lock and login prompts, `open_external` and destructive confirmations, offline/stale indicator, secure-screen cover) has a fixed style the theme cannot change, with enforced contrast and a minimum size. A theme must not be able to disguise a prompt or make the real host unreadable. |
| NXS-SEC-75 | **must** Theme assets (logo, icons) come only from the plugin's `assets/` through the authorized asset endpoint, with size, dimension and decoder limits; no remote URLs and no bundled fonts in v1. Font support, when added, needs a reviewed parser and signed assets. |
| NXS-SEC-76 | **must** The size class and window size are not sent to the server and are not part of any request or header. A variant cannot declare data, actions or capabilities; it only references the page's. |
| NXS-SEC-77 | **must** `show_from`, `priority`, `collapsible_below` and variants are **presentation only**. Data hidden at a size class is still in the response. A page must not rely on them to withhold data; use roles, record rules and field rules (`NXS-SEC-15`). Plugin authoring docs and the compiler's output must say so, and the compiler warns when a field marked sensitive by the model is bound to a column that is only hidden by size. |

Why 77 matters: a compact layout that omits the `salary` column still receives `salary` if the data source asks for it. The
`fields` of a data source are the same for every class, so the field rules (what the caller may read) decide, not the layout.

## 9. Acceptance criteria

- One `nexus_pages/` page renders correctly at 360, 600, 840 and 1280 dp, with no horizontal scrolling and no clipped controls,
  in both binaries.
- Crossing a class boundary while resizing keeps input values, focus and scroll, and causes no request.
- `list` shows cards at compact and a table at expanded from the same markup; columns appear per `priority` and `show_from`.
- A malformed responsive attribute, a variant that declares data or actions, an input without `id` in a variant, or a
  variant set that exceeds a limit fails the compile with file and line.
- A theme with a failing contrast pair, an out-of-clamp value, an unknown `nav` style, a remote logo URL or a font file is
  refused in native, and the app falls back to the built-in default and says why in the plugin's problems list.
- The trust UI is identical under any theme.
- A hidden-by-size sensitive field still triggers the compiler warning, and a role without read access never receives it.
- A tablet in landscape, a tablet in split screen, a foldable unfolding and a desktop window dragged narrow all land on the
  expected class.

## 10. Open decisions

| Decision | Recommendation |
|---|---|
| Names of size classes | `compact`, `medium`, `expanded` (the widely used window-size-class names). |
| Boundaries | 600 and 840 dp, with 20 dp hysteresis. Adjust after the first mobile spike. |
| Keep `desk_pages/` and `mobile_pages/` as aliases | No. Nothing is built; keep one directory. |
| Bundled fonts | Not in v1, system stacks only. |
| Height class and orientation | Reserved in the schema, built when a real page needs it. |
| Attribute spelling | Follow Aether: elements use hyphens (`home-menu`), attributes use underscores (`show_from`, `page_size`). |
