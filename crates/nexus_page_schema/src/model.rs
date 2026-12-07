//! Compiled-page types (architecture.md section 5). The JSON is the contract; unknown fields are errors.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const SCHEMA_VERSION: u32 = 1;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Text {
    pub key: String,
    pub default: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Page {
    pub schema: u32,
    pub id: String,
    pub plugin: String,
    pub revision: String,
    pub title: Text,
    pub route: String,
    /// Roles that may see the page in the catalog (any one of them). Empty: the plugin's own roles. Visibility only:
    /// the server checks access on every request (NXS-SEC-10).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub roles: Vec<String>,
    /// Must equal the set of widgets used in `root` (checked by the validator).
    pub requires_widgets: Vec<Widget>,
    #[serde(default)]
    pub requires_device: Vec<DeviceKind>,
    #[serde(default)]
    pub offline: Offline,
    /// Set by the server when derived from a web page (section 5.1a).
    #[serde(default)]
    pub derived: bool,
    #[serde(default)]
    pub data: Vec<DataSource>,
    pub root: Node,
    #[serde(default)]
    pub actions: Vec<Action>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Offline {
    pub policy: OfflinePolicy,
}

impl Default for Offline {
    fn default() -> Self {
        Self { policy: OfflinePolicy::None }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OfflinePolicy {
    None,
    Read,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum DataSource {
    Record {
        id: String,
        model: String,
        fields: Vec<String>,
        page_size: u32,
    },
    Operation {
        id: String,
        operation: String,
    },
}

impl DataSource {
    pub fn id(&self) -> &str {
        match self {
            Self::Record { id, .. } | Self::Operation { id, .. } => id,
        }
    }
}

/// The closed v1 widget catalog (section 5.3). An unknown widget fails to parse.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Widget {
    Row,
    Column,
    Rows,
    Columns,
    Spacer,
    Scroll,
    Grid,
    MasterDetail,
    Section,
    Responsive,
    Text,
    Icon,
    Image,
    Button,
    TextInput,
    SearchInput,
    Checkbox,
    Selection,
    List,
    RecordDetail,
    Form,
    EmptyState,
}

impl Widget {
    pub const ALL: [Widget; 22] = [
        Widget::Row, Widget::Column, Widget::Rows, Widget::Columns, Widget::Spacer, Widget::Scroll,
        Widget::Grid, Widget::MasterDetail, Widget::Section, Widget::Responsive, Widget::Text,
        Widget::Icon, Widget::Image, Widget::Button, Widget::TextInput, Widget::SearchInput,
        Widget::Checkbox, Widget::Selection, Widget::List, Widget::RecordDetail, Widget::Form,
        Widget::EmptyState,
    ];

    /// Widgets that bind a page field to user input.
    pub fn is_input(self) -> bool {
        matches!(self, Self::TextInput | Self::SearchInput | Self::Checkbox | Self::Selection)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SizeClass {
    Compact,
    Medium,
    Expanded,
}

/// `5` or `{"base": 1, "medium": 2}`; resolved on the client at render time (section 5.3a).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Responsive<T> {
    One(T),
    Sized(Sized<T>),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Sized<T> {
    pub base: T,
    #[serde(default = "none", skip_serializing_if = "Option::is_none")]
    pub medium: Option<T>,
    #[serde(default = "none", skip_serializing_if = "Option::is_none")]
    pub expanded: Option<T>,
}

fn none<T>() -> Option<T> {
    None
}

impl<T: Copy> Responsive<T> {
    /// The value for a size class: the nearest smaller class that sets one.
    pub fn resolve(&self, class: SizeClass) -> T {
        match self {
            Self::One(v) => *v,
            Self::Sized(s) => match class {
                SizeClass::Expanded => s.expanded.or(s.medium).unwrap_or(s.base),
                SizeClass::Medium => s.medium.unwrap_or(s.base),
                SizeClass::Compact => s.base,
            },
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Presentation {
    Auto,
    Table,
    Cards,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Column {
    pub field: String,
    pub label: String,
    /// 1 (always shown) to 3 (first to drop on small screens).
    #[serde(default = "one")]
    pub priority: u8,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub show_from: Option<SizeClass>,
}

fn one() -> u8 {
    1
}

/// One node of the page tree. Only the properties a widget uses are set.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Node {
    pub widget: Widget,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub children: Vec<Node>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub columns: Vec<Column>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<Text>,
    /// Record field this widget shows or edits.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub field: Option<String>,
    /// Action run on press / row open.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub action: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub presentation: Option<Presentation>,
    /// `grid` column count.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cols: Option<Responsive<u32>>,
    /// Named server fact (`can.create`, ...) or boolean record field. A hint only (NXS-SEC-10).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub visible_if: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enabled_if: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeviceKind {
    Camera,
    ScanCode,
    FilePick,
    Location,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RecordOp {
    Create,
    Update,
    Delete,
}

/// A declared reference such as `row.id`; the only way values flow (section 5.4).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ParamRef {
    pub from: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Action {
    Navigate {
        id: String,
        page: String,
        #[serde(default)]
        params: BTreeMap<String, ParamRef>,
    },
    Refresh {
        id: String,
    },
    Invoke {
        id: String,
        source: String,
        /// Required for `record` sources, absent for `operation` sources.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        operation: Option<RecordOp>,
    },
    OpenExternal {
        id: String,
        /// Reference to a field holding an https URL; never a literal URL.
        url_from: ParamRef,
    },
    Device {
        id: String,
        device: DeviceKind,
        /// `input.<field>`
        target: String,
    },
}

impl Action {
    pub fn id(&self) -> &str {
        match self {
            Self::Navigate { id, .. }
            | Self::Refresh { id }
            | Self::Invoke { id, .. }
            | Self::OpenExternal { id, .. }
            | Self::Device { id, .. } => id,
        }
    }
}
