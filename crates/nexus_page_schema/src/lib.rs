//! Compiled-page schema, widget catalog, validator and compatibility checks. No I/O, no UI.

mod model;
pub use model::*;

use std::collections::BTreeSet;

pub const MAX_DEPTH: usize = 16;
pub const MAX_NODES: usize = 2_000;
pub const MAX_PAGE_BYTES: usize = 1 << 20;
pub const MAX_STRING_BYTES: usize = 4 << 10;
pub const MAX_LIST_PAGE_SIZE: u32 = 200;

/// A problem with a page. `code` is stable and is what the fixture corpus asserts on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Violation {
    pub code: &'static str,
    pub path: String,
    pub message: String,
}

fn v(code: &'static str, path: &str, message: impl Into<String>) -> Violation {
    Violation { code, path: path.to_string(), message: message.into() }
}

/// Parse and validate in one step. This is the only entry point a client needs.
pub fn check(bytes: &[u8]) -> Result<Page, Vec<Violation>> {
    if bytes.len() > MAX_PAGE_BYTES {
        return Err(vec![v("too_large", "", format!("{} bytes", bytes.len()))]);
    }
    let value: serde_json::Value =
        serde_json::from_slice(bytes).map_err(|e| vec![v("malformed", "", e.to_string())])?;
    // Check the version first so a newer schema is "unsupported", not "malformed".
    match value.get("schema").and_then(|s| s.as_u64()) {
        Some(n) if n == u64::from(SCHEMA_VERSION) => {}
        Some(n) => return Err(vec![v("schema_unsupported", "schema", format!("schema {n}"))]),
        None => return Err(vec![v("malformed", "schema", "missing schema")]),
    }
    let mut out = Vec::new();
    long_strings(&value, "", &mut out);
    if !out.is_empty() {
        return Err(out);
    }
    let page: Page =
        serde_json::from_value(value).map_err(|e| vec![v("malformed", "", e.to_string())])?;
    let out = validate(&page);
    if out.is_empty() { Ok(page) } else { Err(out) }
}

fn long_strings(val: &serde_json::Value, path: &str, out: &mut Vec<Violation>) {
    use serde_json::Value::*;
    match val {
        String(s) if s.len() > MAX_STRING_BYTES => {
            out.push(v("string_too_long", path, format!("{} bytes", s.len())))
        }
        Array(a) => a.iter().enumerate().for_each(|(i, x)| long_strings(x, &format!("{path}/{i}"), out)),
        Object(m) => m.iter().for_each(|(k, x)| long_strings(x, &format!("{path}/{k}"), out)),
        _ => {}
    }
}

/// Structural and cross-reference checks on an already-parsed page.
pub fn validate(page: &Page) -> Vec<Violation> {
    let mut out = Vec::new();

    if !ident(&page.id, true) {
        out.push(v("bad_id", "id", "ids use a-z, 0-9, '_' and '.'"));
    }
    // NXS-SEC-14: a page names its own plugin and carries no host.
    if !page.id.starts_with(&format!("{}.", page.plugin)) {
        out.push(v("bad_id", "id", "page id must start with its plugin name"));
    }
    if !page.route.starts_with('/') || page.route.contains("://") || page.route.starts_with("//") {
        out.push(v("bad_route", "route", "route must be an absolute in-app path"));
    }

    let role_ok = |r: &str| {
        !r.is_empty() && r.len() <= 64 && r.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
    };
    if let Some(bad) = page.roles.iter().find(|r| !role_ok(r)) {
        out.push(v("invalid", "roles", format!("{bad:?} is not a role name")));
    }

    // Data sources.
    let mut data_ids = BTreeSet::new();
    for (i, d) in page.data.iter().enumerate() {
        let path = format!("data/{i}");
        if !data_ids.insert(d.id()) {
            out.push(v("duplicate_id", &path, d.id()));
        }
        if let DataSource::Record { page_size, fields, .. } = d {
            if *page_size == 0 || *page_size > MAX_LIST_PAGE_SIZE {
                out.push(v("page_size", &path, format!("page_size {page_size} not in 1..={MAX_LIST_PAGE_SIZE}")));
            }
            if fields.is_empty() {
                out.push(v("invalid", &path, "record source requests no fields"));
            }
        }
    }

    // Tree walk.
    let mut w = Walk::default();
    w.node(&page.root, 1, "root", &data_ids, &mut out);
    if w.nodes > MAX_NODES {
        out.push(v("too_many_nodes", "root", format!("{} nodes", w.nodes)));
    }
    if w.depth > MAX_DEPTH {
        out.push(v("too_deep", "root", format!("depth {}", w.depth)));
    }
    let declared: BTreeSet<_> = page.requires_widgets.iter().copied().collect();
    if declared != w.widgets {
        out.push(v("widgets_mismatch", "requires_widgets", "must list exactly the widgets the page uses"));
    }

    // Actions.
    let mut action_ids = BTreeSet::new();
    for (i, a) in page.actions.iter().enumerate() {
        let path = format!("actions/{i}");
        if !action_ids.insert(a.id()) {
            out.push(v("duplicate_id", &path, a.id()));
        }
        match a {
            Action::Refresh { .. } => {}
            Action::Navigate { params, .. } => {
                for (k, p) in params {
                    reference(&p.from, &["row", "param", "input", "data"], &format!("{path}/params/{k}"), &mut out);
                }
            }
            Action::Invoke { source, operation, .. } => {
                match page.data.iter().find(|d| d.id() == source) {
                    None => out.push(v("unknown_data", &path, source.clone())),
                    Some(DataSource::Record { .. }) if operation.is_none() => {
                        out.push(v("invalid", &path, "invoke on a record source needs an operation"))
                    }
                    Some(DataSource::Operation { .. }) if operation.is_some() => {
                        out.push(v("invalid", &path, "record operation on an operation source"))
                    }
                    _ => {}
                }
            }
            Action::OpenExternal { url_from, .. } => {
                reference(&url_from.from, &["row", "data"], &format!("{path}/url_from"), &mut out)
            }
            Action::Device { device, target, .. } => {
                if !page.requires_device.contains(device) {
                    out.push(v("device_not_declared", &path, format!("{device:?}")));
                }
                match target.strip_prefix("input.") {
                    Some(f) if w.input_fields.contains(f) => {}
                    _ => out.push(v("bad_reference", &path, format!("target {target} is not an input on this page"))),
                }
            }
        }
    }
    for (path, id) in &w.action_refs {
        if !action_ids.contains(id.as_str()) {
            out.push(v("unknown_action", path, id.clone()));
        }
    }
    out
}

#[derive(Default)]
struct Walk {
    nodes: usize,
    depth: usize,
    widgets: BTreeSet<Widget>,
    input_fields: BTreeSet<String>,
    action_refs: Vec<(String, String)>,
}

impl Walk {
    fn node(&mut self, n: &Node, depth: usize, path: &str, data: &BTreeSet<&str>, out: &mut Vec<Violation>) {
        self.nodes += 1;
        self.depth = self.depth.max(depth);
        self.widgets.insert(n.widget);
        if let (true, Some(f)) = (n.widget.is_input(), &n.field) {
            self.input_fields.insert(f.clone());
        }
        if let Some(d) = &n.data {
            if !data.contains(d.as_str()) {
                out.push(v("unknown_data", path, d.clone()));
            }
        }
        if let Some(a) = &n.action {
            self.action_refs.push((path.to_string(), a.clone()));
        }
        for c in &n.columns {
            if !(1..=3).contains(&c.priority) {
                out.push(v("invalid", path, format!("column priority {} not in 1..=3", c.priority)));
            }
        }
        // Stop descending past the limit: a hostile page need not be walked in full.
        if depth > MAX_DEPTH || self.nodes > MAX_NODES {
            return;
        }
        for (i, c) in n.children.iter().enumerate() {
            self.node(c, depth + 1, &format!("{path}/children/{i}"), data, out);
        }
    }
}

/// `a.b_c` style identifiers.
fn ident(s: &str, allow_dot: bool) -> bool {
    !s.is_empty()
        && s.len() <= 128
        && s.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || (allow_dot && b == b'.'))
}

/// Only declared reference forms (`row.id`, `param.x`, ...) may carry a value (section 5.4).
fn reference(s: &str, allowed: &[&str], path: &str, out: &mut Vec<Violation>) {
    let ok = s.split_once('.').is_some_and(|(scope, rest)| {
        allowed.contains(&scope) && !rest.is_empty() && rest.split('.').all(|p| ident(p, false))
    });
    if !ok {
        out.push(v("bad_reference", path, format!("{s:?} is not a declared reference")));
    }
}

/// What this client build can render.
#[derive(Debug, Clone)]
pub struct ClientCaps {
    pub widgets: BTreeSet<Widget>,
    pub devices: BTreeSet<DeviceKind>,
}

impl ClientCaps {
    /// A client with the full v1 catalog and the given device features.
    pub fn full(devices: impl IntoIterator<Item = DeviceKind>) -> Self {
        Self { widgets: Widget::ALL.into_iter().collect(), devices: devices.into_iter().collect() }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Compat {
    /// Page cannot be opened: "update the app".
    pub missing_widgets: Vec<Widget>,
    /// Page opens, but these device actions are shown disabled ("not supported on this device").
    pub missing_devices: Vec<DeviceKind>,
}

impl Compat {
    pub fn can_open(&self) -> bool {
        self.missing_widgets.is_empty()
    }
}

pub fn compat(page: &Page, caps: &ClientCaps) -> Compat {
    Compat {
        missing_widgets: page.requires_widgets.iter().copied().filter(|w| !caps.widgets.contains(w)).collect(),
        missing_devices: page.requires_device.iter().copied().filter(|d| !caps.devices.contains(d)).collect(),
    }
}

#[cfg(test)]
mod tests;
