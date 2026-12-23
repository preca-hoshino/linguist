import type {
  InspectorFieldMessage,
  JsonObject,
  JsonValue,
  ScriptItem,
  ScriptScope,
} from "@/features/catalog/types";

export type UiTone = "neutral" | "info" | "success" | "warning" | "danger";

export interface UiBadgeSpec {
  text: string;
  tone: UiTone;
}

export interface UiTree {
  groups: UiGroupNode[];
}

export interface UiGroupNode {
  id: string;
  title: string;
  description?: string;
  icon?: string;
  collapsible: boolean;
  defaultCollapsed: boolean;
  badge?: UiBadgeSpec;
  toggleKey?: string;
  toggleValue?: boolean;
  toggleHasOnChange: boolean;
  order: number;
  placement: string;
  children: UiBlockNode[];
}

export type UiBlockNode =
  | ({ kind: "row" } & UiRowNode)
  | ({ kind: "tabs" } & UiTabsNode)
  | ({ kind: "repeater" } & UiRepeaterNode)
  | {
      kind: "helpBox";
      title?: string;
      message: string;
      tone: UiTone;
    }
  | {
      kind: "divider";
      label?: string;
    }
  | {
      kind: "spacer";
      size: string;
    };

export interface UiRowNode {
  label?: string;
  tooltip?: string;
  description?: string;
  layout: string;
  columns?: number;
  align: string;
  gap: string;
  indent: number;
  disabled: boolean;
  items: UiControlNode[];
}

export interface UiTabsNode {
  id: string;
  bindKey?: string;
  activeTab: string;
  variant: string;
  indent: number;
  disabled: boolean;
  hasOnChange: boolean;
  tabs: UiTabPanelNode[];
}

export interface UiTabPanelNode {
  id: string;
  label: string;
  icon?: string;
  badge?: string;
  disabled: boolean;
  children: UiBlockNode[];
}

export interface UiRepeaterNode {
  key: string;
  label?: string;
  description?: string;
  itemLabel?: string;
  addLabel?: string;
  minItems: number;
  maxItems: number;
  reorderable: boolean;
  defaultItem: JsonValue;
  indent: number;
  disabled: boolean;
  items: UiRepeaterItemNode[];
}

export interface UiRepeaterItemNode {
  index: number;
  children: UiBlockNode[];
}

export interface UiSelectOption {
  value: string;
  label: string;
  description?: string;
  disabled: boolean;
}

export interface UiButtonConfirm {
  title: string;
  description: string;
  destructive: boolean;
}

export interface UiControlCommon {
  label?: string;
  tooltip?: string;
  span?: number;
  width?: string;
  disabled: boolean;
  reactive: boolean;
}

export type UiControlNode =
  | ({
      kind: "text";
      content: string;
      variant: string;
      copyable: boolean;
      truncate: boolean;
    } & UiControlCommon)
  | ({
      kind: "badge";
      text: string;
      tone: UiTone;
    } & UiControlCommon)
  | ({
      kind: "stat";
      title: string;
      value: string;
      unit?: string;
      hint?: string;
    } & UiControlCommon)
  | ({
      kind: "progress";
      value: number;
      max: number;
      tone: UiTone;
    } & UiControlCommon)
  | ({
      kind: "helpBox";
      title?: string;
      message: string;
      tone: UiTone;
    } & UiControlCommon)
  | ({
      kind: "spacer";
    } & UiControlCommon)
  | ({
      kind: "textInput";
      key: string;
      value: string;
      placeholder?: string;
      mono: boolean;
      prefix?: string;
      suffix?: string;
      maxLength?: number;
      pattern?: string;
      clearable: boolean;
    } & UiControlCommon)
  | ({
      kind: "textarea";
      key: string;
      value: string;
      placeholder?: string;
      rows: number;
      mono: boolean;
      maxLength?: number;
    } & UiControlCommon)
  | ({
      kind: "secretInput";
      key: string;
      hasValue: boolean;
      placeholder?: string;
    } & UiControlCommon)
  | ({
      kind: "number";
      key: string;
      value: JsonValue;
      integer: boolean;
      decimalString: boolean;
      min?: number;
      max?: number;
      step?: number;
      unit?: string;
      placeholder?: string;
    } & UiControlCommon)
  | ({
      kind: "slider";
      key: string;
      value: number;
      min: number;
      max: number;
      step: number;
      showInput: boolean;
      unit?: string;
    } & UiControlCommon)
  | ({
      kind: "jsonInput";
      key: string;
      value: JsonValue;
      rows: number;
      placeholder?: string;
    } & UiControlCommon)
  | ({
      kind: "toggle";
      key: string;
      value: boolean;
      style: string;
    } & UiControlCommon)
  | ({
      kind: "select";
      key: string;
      value: string;
      options: UiSelectOption[];
      placeholder?: string;
      searchable: boolean;
      clearable: boolean;
    } & UiControlCommon)
  | ({
      kind: "radio";
      key: string;
      value: string;
      options: UiSelectOption[];
      variant: string;
      orientation: string;
    } & UiControlCommon)
  | ({
      kind: "multiSelect";
      key: string;
      value: string[];
      options: UiSelectOption[];
      maxSelected?: number;
    } & UiControlCommon)
  | ({
      kind: "tagsInput";
      key: string;
      value: string[];
      placeholder?: string;
      suggestions?: string[];
      maxItems?: number;
    } & UiControlCommon)
  | ({
      kind: "kvList";
      key: string;
      value: Record<string, string>;
      keyPlaceholder?: string;
      valuePlaceholder?: string;
      addLabel?: string;
      secretValues: boolean;
      maxRows: number;
    } & UiControlCommon)
  | ({
      kind: "entityPicker";
      key: string;
      value: JsonValue;
      entityType: string;
      multiple: boolean;
      valueField: string;
      filterTags?: string[];
      placeholder?: string;
    } & UiControlCommon)
  | ({
      kind: "button";
      id: string;
      text: string;
      variant: string;
      icon?: string;
      loadingLabel?: string;
      confirm?: UiButtonConfirm;
    } & UiControlCommon);

export interface UiToast {
  message: string;
  tone: UiTone;
}

export interface UiModal {
  title: string;
  content: string;
  format: string;
}

export interface InspectorExecutionResult {
  tree: UiTree;
  config: JsonObject;
  configVersion: number;
  uiState: JsonObject;
  activeTabs: Record<string, string>;
  secretKeys: string[];
  errors?: InspectorFieldMessage[];
  warnings?: InspectorFieldMessage[];
  toasts?: UiToast[];
  modal?: UiModal | null;
  stale?: boolean;
}

export interface InspectorEntityDraft {
  id?: string;
  slug?: string;
  name?: string;
  icon?: string;
  enabled?: boolean;
}

export interface InspectorBaseRequest {
  scope: ScriptScope;
  entityId?: string;
  entityDraft?: InspectorEntityDraft;
  script: ScriptItem;
  uiState?: JsonObject;
  activeTabs?: Record<string, string>;
  mode?: "create" | "edit" | "preview";
}

export interface InspectorEventRequest extends InspectorBaseRequest {
  kind: "change" | "click" | "reset" | "validate";
  key?: string;
  oldValue?: JsonValue;
  newValue?: JsonValue;
  controlId?: string;
}

export interface EntityPickerOption {
  id: string;
  slug: string;
  name: string;
  icon: string;
  enabled: boolean;
  parentId?: string;
  parentName?: string;
  parentSlug?: string;
  tags: string[];
}
