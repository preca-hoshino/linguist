//! Pure-code Unity-style Script Inspector UI tree, safety bounds, and Boa builder bindings.

pub(crate) mod builder;
pub(crate) mod controls;
pub(crate) mod path;

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::models::InspectorFieldMessage;

/// Maximum number of top-level groups permitted per script.
pub const MAX_INSPECTOR_GROUPS: usize = 16;
/// Maximum total controls permitted per script.
pub const MAX_INSPECTOR_CONTROLS: usize = 128;
/// Maximum container nesting depth permitted (`Group -> Tabs -> Repeater -> Row`).
pub const MAX_INSPECTOR_DEPTH: usize = 4;
/// Maximum items allowed inside a single `repeater` array.
pub const MAX_REPEATER_ITEMS: usize = 200;
/// Maximum options allowed in a single `select` / `radio` / `multiSelect`.
pub const MAX_SELECT_OPTIONS: usize = 256;
/// Maximum serialized byte size of a script's non-sensitive `config` object (64 KiB).
pub const MAX_SCRIPT_CONFIG_BYTES: usize = 64 * 1024;
/// Maximum serialized byte size of temporary session `uiState` (64 KiB).
pub const MAX_UI_STATE_BYTES: usize = 64 * 1024;
/// Maximum character length for control text labels, descriptions, or messages.
pub const MAX_UI_TEXT_CHARS: usize = 4096;
/// Maximum character length for modal body content.
pub const MAX_MODAL_CONTENT_CHARS: usize = 16_384;

/// Allowed icon identifiers accepted by group headers, tabs, and action buttons.
pub const ALLOWED_UI_ICONS: &[&str] = &[
    "activity",
    "alert-triangle",
    "bell",
    "boxes",
    "check-circle",
    "clock",
    "code",
    "coins",
    "cpu",
    "database",
    "filter",
    "flame",
    "gauge",
    "git-branch",
    "globe",
    "heart-pulse",
    "info",
    "key",
    "layers",
    "lock",
    "plug",
    "refresh-cw",
    "route",
    "server",
    "settings",
    "shield",
    "sliders",
    "sparkles",
    "tag",
    "terminal",
    "wrench",
    "zap",
];

/// Returns whether `icon` is in the strict Inspector icon allowlist.
#[must_use]
pub fn is_allowed_ui_icon(icon: &str) -> bool {
    ALLOWED_UI_ICONS.contains(&icon)
}

/// Visual tone shared by badges, help boxes, toasts, and progress bars.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum UiTone {
    /// Neutral / muted styling.
    #[default]
    Neutral,
    /// Informational accent styling.
    Info,
    /// Positive / healthy styling.
    Success,
    /// Cautionary styling.
    Warning,
    /// Error / destructive styling.
    Danger,
}

impl UiTone {
    /// Parses a tone string from script arguments.
    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "neutral" | "default" => Some(Self::Neutral),
            "info" => Some(Self::Info),
            "success" => Some(Self::Success),
            "warning" | "warn" => Some(Self::Warning),
            "danger" | "error" | "destructive" => Some(Self::Danger),
            _ => None,
        }
    }
}

/// Optional badge rendered inside a group header or tab label.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct UiBadgeSpec {
    /// Badge text.
    pub text: String,
    /// Visual tone.
    #[serde(default)]
    pub tone: UiTone,
}

/// Rendered UI tree produced by executing `onInspector(ui, config, ctx)`.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct UiTree {
    /// Ordered top-level Inspector groups.
    #[serde(default)]
    pub groups: Vec<UiGroupNode>,
}

/// Top-level Inspector group card (Unity `FoldoutHeaderGroup` / `ToggleGroup` / `Box`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct UiGroupNode {
    /// Stable group identifier unique within the script.
    pub id: String,
    /// Display title.
    pub title: String,
    /// Optional subtitle description.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// Optional validated icon name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    /// Whether the group can be collapsed.
    #[serde(default)]
    pub collapsible: bool,
    /// Initial collapsed state when `collapsible` is true.
    #[serde(default)]
    pub default_collapsed: bool,
    /// Optional header badge.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub badge: Option<UiBadgeSpec>,
    /// Optional boolean config key toggled by a header switch (`toggleGroup`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub toggle_key: Option<String>,
    /// Current boolean value when `toggle_key` is set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub toggle_value: Option<bool>,
    /// Whether the header toggle has an attached `onChange` callback.
    #[serde(default)]
    pub toggle_has_on_change: bool,
    /// Optional display sort hint (`0` default).
    #[serde(default)]
    pub order: i32,
    /// Placement hint (`"properties"` default, `"tab"` reserved).
    #[serde(default = "default_placement")]
    pub placement: String,
    /// Ordered group body blocks.
    #[serde(default)]
    pub children: Vec<UiBlockNode>,
}

/// Default group placement inside entity properties.
fn default_placement() -> String {
    "properties".to_string()
}

/// Block-level element inside a group, tab panel, or repeater item.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum UiBlockNode {
    /// Horizontal row of controls with optional left-hand label.
    Row(UiRowNode),
    /// Tab container switching between sub-panels.
    Tabs(UiTabsNode),
    /// Dynamic reorderable list of structured items.
    Repeater(UiRepeaterNode),
    /// Full-width informational/warning/error banner.
    HelpBox {
        /// Optional heading.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        title: Option<String>,
        /// Banner body text.
        message: String,
        /// Visual tone.
        #[serde(default)]
        tone: UiTone,
    },
    /// Visual horizontal separator with optional center label.
    Divider {
        /// Optional divider label.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        label: Option<String>,
    },
    /// Vertical spacing block.
    Spacer {
        /// Spacing scale (`"sm"`, `"md"`, `"lg"`).
        #[serde(default = "default_spacer_size")]
        size: String,
    },
}

/// Default spacer size.
fn default_spacer_size() -> String {
    "md".to_string()
}

/// Horizontal row inside a group/panel (Unity `BeginHorizontal` + `PrefixLabel`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct UiRowNode {
    /// Optional left-side label.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// Optional tooltip on the row label.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tooltip: Option<String>,
    /// Optional helper text beneath the row.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// Layout mode (`"auto"`, `"grid"`, `"split"`, `"inline"`).
    #[serde(default = "default_row_layout")]
    pub layout: String,
    /// Optional explicit grid column count (`1..=4`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub columns: Option<u8>,
    /// Cross-axis alignment (`"start"`, `"center"`, `"end"`, `"stretch"`).
    #[serde(default = "default_row_align")]
    pub align: String,
    /// Gap size (`"sm"`, `"md"`, `"lg"`).
    #[serde(default = "default_spacer_size")]
    pub gap: String,
    /// Indentation level (`0..=3`, Unity `EditorGUI.indentLevel`).
    #[serde(default)]
    pub indent: u8,
    /// Whether every control in this row is disabled (`EditorGUI.BeginDisabledGroup`).
    #[serde(default)]
    pub disabled: bool,
    /// Ordered controls placed in this row.
    #[serde(default)]
    pub items: Vec<UiControlNode>,
}

/// Default row layout.
fn default_row_layout() -> String {
    "auto".to_string()
}

/// Default row alignment.
fn default_row_align() -> String {
    "center".to_string()
}

/// Tab container node (Unity `GUILayout.Toolbar` / Odin `TabGroup`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct UiTabsNode {
    /// Stable tab container identifier.
    pub id: String,
    /// Optional config key bound to the active tab ID.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bind_key: Option<String>,
    /// Currently active tab ID.
    pub active_tab: String,
    /// Visual style (`"pills"`, `"underline"`, `"boxed"`).
    #[serde(default = "default_tabs_variant")]
    pub variant: String,
    /// Indentation level (`0..=3`).
    #[serde(default)]
    pub indent: u8,
    /// Whether switching tabs is disabled.
    #[serde(default)]
    pub disabled: bool,
    /// Whether this tab container has an attached `onChange` callback.
    #[serde(default)]
    pub has_on_change: bool,
    /// Ordered tab definitions and their rendered panels.
    #[serde(default)]
    pub tabs: Vec<UiTabPanelNode>,
}

/// Default tabs visual style.
fn default_tabs_variant() -> String {
    "pills".to_string()
}

/// Single tab definition inside [`UiTabsNode`].
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct UiTabPanelNode {
    /// Tab identifier.
    pub id: String,
    /// Display tab label.
    pub label: String,
    /// Optional validated icon name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    /// Optional badge text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub badge: Option<String>,
    /// Whether this tab cannot be selected.
    #[serde(default)]
    pub disabled: bool,
    /// Rendered blocks inside this tab panel.
    #[serde(default)]
    pub children: Vec<UiBlockNode>,
}

/// Dynamic structured list node (Unity `ReorderableList`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct UiRepeaterNode {
    /// Bound config array key (or nested path).
    pub key: String,
    /// Optional section label.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// Optional helper description.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// Display prefix for each item header (e.g. `"阶梯"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub item_label: Option<String>,
    /// Label for the add-item button.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub add_label: Option<String>,
    /// Minimum required items.
    #[serde(default)]
    pub min_items: usize,
    /// Maximum allowed items.
    #[serde(default = "default_max_repeater_items")]
    pub max_items: usize,
    /// Whether items can be reordered.
    #[serde(default = "default_true")]
    pub reorderable: bool,
    /// Default object appended when the user clicks Add.
    pub default_item: Value,
    /// Indentation level (`0..=3`).
    #[serde(default)]
    pub indent: u8,
    /// Whether editing is disabled.
    #[serde(default)]
    pub disabled: bool,
    /// Rendered blocks for each existing element in the array.
    #[serde(default)]
    pub items: Vec<UiRepeaterItemNode>,
}

/// Default upper limit for repeater items.
const fn default_max_repeater_items() -> usize {
    MAX_REPEATER_ITEMS
}

/// Default `true` helper.
const fn default_true() -> bool {
    true
}

/// One rendered element inside [`UiRepeaterNode`].
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct UiRepeaterItemNode {
    /// Zero-based index within the array.
    pub index: usize,
    /// Rendered blocks for this element.
    #[serde(default)]
    pub children: Vec<UiBlockNode>,
}

/// Option entry shared by `select`, `radio`, and `multiSelect`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct UiSelectOption {
    /// Option value persisted in config.
    pub value: String,
    /// Display label.
    pub label: String,
    /// Optional secondary description.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// Whether this option cannot be selected.
    #[serde(default)]
    pub disabled: bool,
}

/// Optional confirmation dialog configuration for an action button.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct UiButtonConfirm {
    /// Dialog heading.
    pub title: String,
    /// Confirmation message.
    pub description: String,
    /// Whether the confirm button uses destructive styling.
    #[serde(default)]
    pub destructive: bool,
}

/// Common layout and interactivity metadata attached to every control node.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct UiControlCommon {
    /// Optional inline field label.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// Optional hover tooltip.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tooltip: Option<String>,
    /// Optional grid column span (`1..=4`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub span: Option<u8>,
    /// Optional explicit width hint (`"auto"`, `"full"`, `"sm"`, `"md"`, `"lg"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<String>,
    /// Whether this control is disabled.
    #[serde(default)]
    pub disabled: bool,
    /// Whether this control registered an `onChange` callback or `reactive: true`.
    #[serde(default)]
    pub reactive: bool,
}

/// Leaf control rendered inside a [`UiRowNode`].
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "kind", rename_all = "camelCase")]
#[allow(clippy::large_enum_variant)]
pub enum UiControlNode {
    /// Plain read-only text (`LabelField`).
    Text {
        /// Display text.
        content: String,
        /// Visual style (`"default"`, `"muted"`, `"title"`, `"mono"`, `"code"`).
        #[serde(default = "default_text_variant")]
        variant: String,
        /// Whether to show a copy-to-clipboard button.
        #[serde(default)]
        copyable: bool,
        /// Whether long text truncates with ellipsis.
        #[serde(default)]
        truncate: bool,
        /// Shared layout attributes.
        #[serde(flatten)]
        common: UiControlCommon,
    },
    /// Inline status badge.
    Badge {
        /// Badge text.
        text: String,
        /// Visual tone.
        #[serde(default)]
        tone: UiTone,
        /// Shared layout attributes.
        #[serde(flatten)]
        common: UiControlCommon,
    },
    /// Key-value metric/readout display.
    Stat {
        /// Metric caption.
        title: String,
        /// Metric value string.
        value: String,
        /// Optional unit suffix.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        unit: Option<String>,
        /// Optional hint text.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        hint: Option<String>,
        /// Shared layout attributes.
        #[serde(flatten)]
        common: UiControlCommon,
    },
    /// Visual progress bar (`EditorGUI.ProgressBar`).
    Progress {
        /// Current value.
        value: f64,
        /// Upper bound.
        max: f64,
        /// Visual tone.
        #[serde(default)]
        tone: UiTone,
        /// Shared layout attributes.
        #[serde(flatten)]
        common: UiControlCommon,
    },
    /// Inline callout banner (`EditorGUILayout.HelpBox`).
    HelpBox {
        /// Optional heading.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        title: Option<String>,
        /// Message body.
        message: String,
        /// Visual tone.
        #[serde(default)]
        tone: UiTone,
        /// Shared layout attributes.
        #[serde(flatten)]
        common: UiControlCommon,
    },
    /// Flexible inline spacer.
    Spacer {
        /// Shared layout attributes.
        #[serde(flatten)]
        common: UiControlCommon,
    },
    /// Single-line text input (`TextField`).
    TextInput {
        /// Bound config key/path.
        key: String,
        /// Current string value.
        value: String,
        /// Optional placeholder.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        placeholder: Option<String>,
        /// Whether to render with monospace font.
        #[serde(default)]
        mono: bool,
        /// Optional prefix adornment.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        prefix: Option<String>,
        /// Optional suffix adornment.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        suffix: Option<String>,
        /// Optional max character count.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        max_length: Option<usize>,
        /// Optional regex validation hint.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pattern: Option<String>,
        /// Whether to show a quick clear button.
        #[serde(default)]
        clearable: bool,
        /// Shared layout attributes.
        #[serde(flatten)]
        common: UiControlCommon,
    },
    /// Multi-line text input (`TextArea`).
    Textarea {
        /// Bound config key/path.
        key: String,
        /// Current string value.
        value: String,
        /// Optional placeholder.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        placeholder: Option<String>,
        /// Visible text rows (`2..=20`).
        #[serde(default = "default_textarea_rows")]
        rows: u8,
        /// Whether to render with monospace font.
        #[serde(default)]
        mono: bool,
        /// Optional max character count.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        max_length: Option<usize>,
        /// Shared layout attributes.
        #[serde(flatten)]
        common: UiControlCommon,
    },
    /// Encrypted secret input (`PasswordField`) — never transmits stored secret plaintext.
    SecretInput {
        /// Secret key name stored inside `encrypted_secret_config`.
        key: String,
        /// Whether a persisted secret currently exists for this key.
        has_value: bool,
        /// Optional placeholder.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        placeholder: Option<String>,
        /// Shared layout attributes.
        #[serde(flatten)]
        common: UiControlCommon,
    },
    /// Integer, floating-point, or exact decimal-string numeric input (`IntField` / `FloatField`).
    Number {
        /// Bound config key/path.
        key: String,
        /// Current value (number or decimal string when `decimal_string` is true).
        value: Value,
        /// Restrict to integer values.
        #[serde(default)]
        integer: bool,
        /// Persist exact decimal string (ideal for `rust_decimal` billing).
        #[serde(default)]
        decimal_string: bool,
        /// Optional minimum value.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        min: Option<f64>,
        /// Optional maximum value.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        max: Option<f64>,
        /// Optional increment step.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        step: Option<f64>,
        /// Optional unit suffix (e.g. `"ms"`, `"USD"`).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        unit: Option<String>,
        /// Optional placeholder.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        placeholder: Option<String>,
        /// Shared layout attributes.
        #[serde(flatten)]
        common: UiControlCommon,
    },
    /// Range slider (`Slider` / `[Range]`).
    Slider {
        /// Bound config key/path.
        key: String,
        /// Current numeric value.
        value: f64,
        /// Minimum value.
        min: f64,
        /// Maximum value.
        max: f64,
        /// Step increment.
        step: f64,
        /// Whether to render a paired numeric readout/input.
        #[serde(default = "default_true")]
        show_input: bool,
        /// Optional unit suffix.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        unit: Option<String>,
        /// Shared layout attributes.
        #[serde(flatten)]
        common: UiControlCommon,
    },
    /// Structured JSON input box.
    JsonInput {
        /// Bound config key/path.
        key: String,
        /// Current JSON value.
        value: Value,
        /// Visible editor rows.
        #[serde(default = "default_textarea_rows")]
        rows: u8,
        /// Optional placeholder.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        placeholder: Option<String>,
        /// Shared layout attributes.
        #[serde(flatten)]
        common: UiControlCommon,
    },
    /// Boolean toggle switch or checkbox (`Toggle`).
    Toggle {
        /// Bound config key/path.
        key: String,
        /// Current boolean value.
        value: bool,
        /// Visual style (`"switch"` or `"checkbox"`).
        #[serde(default = "default_toggle_style")]
        style: String,
        /// Shared layout attributes.
        #[serde(flatten)]
        common: UiControlCommon,
    },
    /// Single-choice dropdown (`Popup` / `EnumPopup`).
    Select {
        /// Bound config key/path.
        key: String,
        /// Current selected option value.
        value: String,
        /// Available options.
        options: Vec<UiSelectOption>,
        /// Optional placeholder.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        placeholder: Option<String>,
        /// Enable client-side search filter.
        #[serde(default)]
        searchable: bool,
        /// Allow clearing selection to empty string.
        #[serde(default)]
        clearable: bool,
        /// Shared layout attributes.
        #[serde(flatten)]
        common: UiControlCommon,
    },
    /// Radio group or segmented selector (`SelectionGrid`).
    Radio {
        /// Bound config key/path.
        key: String,
        /// Current selected option value.
        value: String,
        /// Available options.
        options: Vec<UiSelectOption>,
        /// Presentation style (`"radio"` or `"segmented"`).
        #[serde(default = "default_radio_variant")]
        variant: String,
        /// Layout orientation (`"horizontal"` or `"vertical"`).
        #[serde(default = "default_radio_orientation")]
        orientation: String,
        /// Shared layout attributes.
        #[serde(flatten)]
        common: UiControlCommon,
    },
    /// Multi-selection checklist/pills (`EnumFlagsField`).
    MultiSelect {
        /// Bound config key/path.
        key: String,
        /// Current selected values.
        value: Vec<String>,
        /// Available options.
        options: Vec<UiSelectOption>,
        /// Optional maximum selections allowed.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        max_selected: Option<usize>,
        /// Shared layout attributes.
        #[serde(flatten)]
        common: UiControlCommon,
    },
    /// Free-form string tags editor.
    TagsInput {
        /// Bound config key/path.
        key: String,
        /// Current tag values.
        value: Vec<String>,
        /// Optional input placeholder.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        placeholder: Option<String>,
        /// Optional quick-pick suggestions.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        suggestions: Vec<String>,
        /// Optional max tags count.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        max_items: Option<usize>,
        /// Shared layout attributes.
        #[serde(flatten)]
        common: UiControlCommon,
    },
    /// Key-value string pair list editor.
    KvList {
        /// Bound config key/path (or secret key namespace when `secret_values` is true).
        key: String,
        /// Current key-value entries (empty values masked when `secret_values` is true).
        value: BTreeMap<String, String>,
        /// Optional key input placeholder.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        key_placeholder: Option<String>,
        /// Optional value input placeholder.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        value_placeholder: Option<String>,
        /// Optional add button label.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        add_label: Option<String>,
        /// Whether values are masked secrets stored in `encrypted_secret_config`.
        #[serde(default)]
        secret_values: bool,
        /// Maximum allowed rows.
        #[serde(default = "default_max_kv_rows")]
        max_rows: usize,
        /// Shared layout attributes.
        #[serde(flatten)]
        common: UiControlCommon,
    },
    /// Catalog entity picker (`EditorGUILayout.ObjectField<T>`).
    EntityPicker {
        /// Bound config key/path.
        key: String,
        /// Current selected ID(s) or slug(s).
        value: Value,
        /// Target catalog entity type (`"provider"`, `"model"`, `"project"`, `"callModel"`, `"route"`, `"mcpServer"`, `"mcpEndpoint"`, `"mcpRoute"`).
        entity_type: String,
        /// Allow selecting multiple entities.
        #[serde(default)]
        multiple: bool,
        /// Which field to store (`"id"` or `"slug"`).
        #[serde(default = "default_entity_value_field")]
        value_field: String,
        /// Optional tag filter.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        filter_tags: Vec<String>,
        /// Optional placeholder.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        placeholder: Option<String>,
        /// Shared layout attributes.
        #[serde(flatten)]
        common: UiControlCommon,
    },
    /// Interactive action button (`GUILayout.Button`).
    Button {
        /// Stable button identifier scoped to its group (or explicit ID).
        id: String,
        /// Button caption.
        text: String,
        /// Visual variant (`"default"`, `"secondary"`, `"outline"`, `"destructive"`, `"ghost"`).
        #[serde(default = "default_button_variant")]
        variant: String,
        /// Optional validated icon name.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        icon: Option<String>,
        /// Optional loading caption while async handler runs.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        loading_label: Option<String>,
        /// Optional confirmation dialog before triggering.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        confirm: Option<UiButtonConfirm>,
        /// Shared layout attributes.
        #[serde(flatten)]
        common: UiControlCommon,
    },
}

/// Default text variant.
fn default_text_variant() -> String {
    "default".to_string()
}

/// Default textarea row count.
const fn default_textarea_rows() -> u8 {
    4
}

/// Default toggle style.
fn default_toggle_style() -> String {
    "switch".to_string()
}

/// Default radio style.
fn default_radio_variant() -> String {
    "radio".to_string()
}

/// Default radio orientation.
fn default_radio_orientation() -> String {
    "horizontal".to_string()
}

/// Default max rows for `kvList`.
const fn default_max_kv_rows() -> usize {
    64
}

/// Default stored value field for `entityPicker`.
fn default_entity_value_field() -> String {
    "id".to_string()
}

/// Default button variant.
fn default_button_variant() -> String {
    "outline".to_string()
}

/// Transient toast emitted by an Inspector callback (`ui.toast`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct UiToast {
    /// Toast text.
    pub message: String,
    /// Visual tone.
    #[serde(default)]
    pub tone: UiTone,
}

/// Transient modal emitted by an Inspector callback (`ui.modal`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct UiModal {
    /// Modal dialog title.
    pub title: String,
    /// Modal body text.
    pub content: String,
    /// Display formatting (`"text"`, `"json"`, `"code"`).
    #[serde(default = "default_modal_format")]
    pub format: String,
}

/// Default modal display format.
fn default_modal_format() -> String {
    "text".to_string()
}

/// Output produced by compiling/dry-running a script's Inspector + validation hooks.
#[derive(Debug, Clone, Default)]
pub struct InspectorCompileProbe {
    /// Whether `onInspector` was executed.
    pub has_inspector: bool,
    /// Default-filled and validated configuration map.
    pub resolved_config: Map<String, Value>,
    /// Keys projected into entity `derived_meta` via `publishToMeta`.
    pub published_meta: Map<String, Value>,
    /// Secret keys declared via `secretInput` / `kvList({ secretValues: true })`.
    pub secret_keys: Vec<String>,
    /// Rendered preview UI tree produced during probe.
    pub preview_tree: UiTree,
    /// Non-blocking validation warnings returned by `onValidate`.
    pub warnings: Vec<InspectorFieldMessage>,
}

/// Result returned by runtime Inspector operations (`init`, `render`, `change`, `click`, `reset`, `validate`).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InspectorExecutionResult {
    /// Rendered UI tree.
    pub tree: UiTree,
    /// Updated full non-sensitive configuration object.
    pub config: Map<String, Value>,
    /// Effective configuration schema version.
    pub config_version: i32,
    /// Updated ephemeral session `uiState`.
    pub ui_state: Map<String, Value>,
    /// Active unbound tab selection map (`tabId -> activePanelId`).
    #[serde(default)]
    pub active_tabs: BTreeMap<String, String>,
    /// Secret keys declared by `onInspector`.
    #[serde(default)]
    pub secret_keys: Vec<String>,
    /// Validation errors (if any).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub errors: Vec<InspectorFieldMessage>,
    /// Validation warnings (if any).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<InspectorFieldMessage>,
    /// Transient toast notifications emitted during event handling.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub toasts: Vec<UiToast>,
    /// Optional modal dialog emitted during event handling.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub modal: Option<UiModal>,
    /// True if a dispatched click/change target disappeared before execution and the view refreshed.
    #[serde(default, skip_serializing_if = "is_false")]
    pub stale: bool,
}

/// Serde skip helper for `false` booleans.
#[allow(clippy::trivially_copy_pass_by_ref)]
const fn is_false(v: &bool) -> bool {
    !*v
}

/// Validates serialized `config` byte budget before persisting or running hooks.
///
/// # Errors
/// Returns an error if the config JSON exceeds [`MAX_SCRIPT_CONFIG_BYTES`].
pub fn validate_config_size(config: &Map<String, Value>) -> anyhow::Result<()> {
    let encoded = serde_json::to_vec(config)?;
    anyhow::ensure!(
        encoded.len() <= MAX_SCRIPT_CONFIG_BYTES,
        "script config exceeds maximum size ({} > {} bytes)",
        encoded.len(),
        MAX_SCRIPT_CONFIG_BYTES
    );
    Ok(())
}

/// Validates serialized `uiState` byte budget.
///
/// # Errors
/// Returns an error if `uiState` exceeds [`MAX_UI_STATE_BYTES`].
pub fn validate_ui_state_size(ui_state: &Map<String, Value>) -> anyhow::Result<()> {
    let encoded = serde_json::to_vec(ui_state)?;
    anyhow::ensure!(
        encoded.len() <= MAX_UI_STATE_BYTES,
        "inspector uiState exceeds maximum size ({} > {} bytes)",
        encoded.len(),
        MAX_UI_STATE_BYTES
    );
    Ok(())
}

/// Parsed `onValidate` result tuple `(valid, errors, warnings, normalized_config)`.
pub type ParsedValidateResult = (
    bool,
    Vec<InspectorFieldMessage>,
    Vec<InspectorFieldMessage>,
    Option<Map<String, Value>>,
);

/// Parses a `onValidate` JS return value into `(valid, errors, warnings, normalized_config)`.
///
/// # Errors
/// Returns an error if the hook returned an invalid shape.
pub fn parse_validate_result(raw: &Value) -> anyhow::Result<ParsedValidateResult> {
    let Some(obj) = raw.as_object() else {
        anyhow::bail!("onValidate must return an object (or undefined)");
    };
    let valid = obj.get("valid").and_then(Value::as_bool).unwrap_or(true);
    let errors = parse_field_messages(obj.get("errors"), "errors")?;
    let warnings = parse_field_messages(obj.get("warnings"), "warnings")?;
    let normalized = match obj.get("normalizedConfig") {
        None | Some(Value::Null) => None,
        Some(Value::Object(map)) => {
            validate_config_size(map)?;
            Some(map.clone())
        }
        Some(_) => anyhow::bail!("onValidate.normalizedConfig must be an object"),
    };
    let effective_valid = valid && errors.is_empty();
    Ok((effective_valid, errors, warnings, normalized))
}

/// Parses an array of `{ key?, groupId?, message }` validation messages.
fn parse_field_messages(
    raw: Option<&Value>,
    field_name: &str,
) -> anyhow::Result<Vec<InspectorFieldMessage>> {
    let Some(val) = raw else {
        return Ok(Vec::new());
    };
    if val.is_null() {
        return Ok(Vec::new());
    }
    let Some(arr) = val.as_array() else {
        anyhow::bail!("onValidate.{field_name} must be an array");
    };
    let mut out = Vec::with_capacity(arr.len().min(64));
    for item in arr.iter().take(64) {
        let Some(obj) = item.as_object() else {
            anyhow::bail!("onValidate.{field_name} entries must be objects");
        };
        let message = obj
            .get("message")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| {
                anyhow::anyhow!("onValidate.{field_name} entry requires non-empty `message`")
            })?
            .chars()
            .take(MAX_UI_TEXT_CHARS)
            .collect();
        let key = obj
            .get("key")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let group_id = obj
            .get("groupId")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        out.push(InspectorFieldMessage {
            key,
            group_id,
            message,
        });
    }
    Ok(out)
}
