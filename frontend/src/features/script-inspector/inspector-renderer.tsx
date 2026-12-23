import { useMemo, useState } from "react";
import { useTranslation } from "react-i18next";
import {
  AlertCircle,
  AlertTriangle,
  ArrowDown,
  ArrowUp,
  ChevronDown,
  ChevronRight,
  ClipboardCopy,
  ClipboardPaste,
  Code2,
  Eye,
  Info,
  MoreVertical,
  Plus,
  RefreshCw,
  RotateCcw,
  ShieldCheck,
  SlidersHorizontal,
  Trash2,
  X,
} from "lucide-react";
import { toast } from "sonner";
import { cn } from "@/lib/utils";
import type {
  InspectorFieldMessage,
  JsonObject,
  JsonValue,
  ScriptDraftItem,
  ScriptScope,
} from "@/features/catalog/types";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import {
  Collapsible,
  CollapsibleContent,
  CollapsibleTrigger,
} from "@/components/ui/collapsible";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import { Separator } from "@/components/ui/separator";
import { Skeleton } from "@/components/ui/skeleton";
import { Switch } from "@/components/ui/switch";
import { Textarea } from "@/components/ui/textarea";
import {
  Tooltip,
  TooltipContent,
  TooltipProvider,
  TooltipTrigger,
} from "@/components/ui/tooltip";
import { resolveUiIcon } from "./icon-map";
import { getConfigPath, scriptHasInspectorSource } from "./path-utils";
import {
  ActionButtonControl,
  EntityPickerControl,
  KvListControl,
  TagsInputControl,
} from "./controls/collection-controls";
import {
  BadgeControl,
  HelpBoxBanner,
  ProgressControl,
  StatControl,
  TextControl,
} from "./controls/display-controls";
import {
  JsonInputControl,
  NumberControl,
  SecretInputControl,
  SliderControl,
  TextareaControl,
  TextInputControl,
} from "./controls/input-controls";
import {
  MultiSelectControl,
  RadioControl,
  SelectControl,
  ToggleControl,
} from "./controls/selection-controls";
import { badgeToneClasses, controlSpanClass, controlWidthClass } from "./controls/tone-styles";
import type {
  InspectorEntityDraft,
  UiBlockNode,
  UiControlNode,
  UiGroupNode,
  UiModal,
  UiRepeaterNode,
  UiRowNode,
  UiTabsNode,
} from "./types";
import { useScriptInspector, type UseScriptInspectorState } from "./use-script-inspector";

interface RenderContext {
  script: ScriptDraftItem;
  inspector: UseScriptInspectorState;
  errorByKey: Map<string, string>;
  warningByKey: Map<string, string>;
}

function LabelWithTooltip({ label, tooltip }: { label: string; tooltip?: string }) {
  return (
    <span className="inline-flex items-center gap-1 text-xs font-medium text-muted-foreground">
      <span>{label}</span>
      {tooltip ? (
        <Tooltip>
          <TooltipTrigger asChild>
            <span className="inline-flex cursor-help text-muted-foreground/75 hover:text-foreground">
              <Info className="size-3" />
            </span>
          </TooltipTrigger>
          <TooltipContent side="top" className="max-w-xs text-xs">
            {tooltip}
          </TooltipContent>
        </Tooltip>
      ) : null}
    </span>
  );
}

function indentPaddingClass(indent: number): string {
  switch (indent) {
    case 1:
      return "ps-4";
    case 2:
      return "ps-8";
    case 3:
      return "ps-12";
    default:
      return "";
  }
}

function renderControlLeaf(node: UiControlNode, rowDisabled: boolean, rctx: RenderContext) {
  const disabled = rowDisabled || node.disabled;
  const boundKey = "key" in node ? node.key : undefined;
  const fieldErr = boundKey ? rctx.errorByKey.get(boundKey) : undefined;
  const fieldWarn = boundKey ? rctx.warningByKey.get(boundKey) : undefined;
  const hasError = Boolean(fieldErr);

  const inputCallbacks = {
    onLocalChange: rctx.inspector.updateConfigLocal,
    onCommitChange: (k: string, prev: JsonValue, next: JsonValue) => {
      void rctx.inspector.dispatchChange(k, prev, next);
    },
    onSecretChange: rctx.inspector.updateSecret,
  };

  const selectionCallbacks = {
    onCommitChange: (k: string, prev: JsonValue, next: JsonValue) => {
      void rctx.inspector.dispatchChange(k, prev, next);
    },
  };

  const collectionCallbacks = {
    onCommitChange: (k: string, prev: JsonValue, next: JsonValue) => {
      void rctx.inspector.dispatchChange(k, prev, next);
    },
    onSecretChange: rctx.inspector.updateSecret,
    onButtonClick: (controlId: string) => {
      void rctx.inspector.dispatchClick(controlId);
    },
  };

  let body: React.ReactNode = null;
  let showOuterLabel = Boolean(node.label);

  switch (node.kind) {
    case "text":
      body = <TextControl node={node} />;
      break;
    case "badge":
      body = <BadgeControl node={node} />;
      break;
    case "stat":
      body = <StatControl node={node} />;
      break;
    case "progress":
      showOuterLabel = false;
      body = <ProgressControl node={node} />;
      break;
    case "helpBox":
      showOuterLabel = false;
      body = <HelpBoxBanner title={node.title} message={node.message} tone={node.tone} />;
      break;
    case "spacer":
      return <div className="flex-1" />;
    case "textInput":
      body = (
        <TextInputControl
          node={node}
          disabled={disabled}
          hasError={hasError}
          callbacks={inputCallbacks}
        />
      );
      break;
    case "textarea":
      body = (
        <TextareaControl
          node={node}
          disabled={disabled}
          hasError={hasError}
          callbacks={inputCallbacks}
        />
      );
      break;
    case "secretInput":
      body = (
        <SecretInputControl
          node={node}
          disabled={disabled}
          hasError={hasError}
          pendingValue={rctx.script.secretValues?.[node.key]}
          callbacks={inputCallbacks}
        />
      );
      break;
    case "number":
      body = (
        <NumberControl
          node={node}
          disabled={disabled}
          hasError={hasError}
          callbacks={inputCallbacks}
        />
      );
      break;
    case "slider":
      body = <SliderControl node={node} disabled={disabled} callbacks={inputCallbacks} />;
      break;
    case "jsonInput":
      body = (
        <JsonInputControl
          node={node}
          disabled={disabled}
          hasError={hasError}
          callbacks={inputCallbacks}
        />
      );
      break;
    case "toggle":
      showOuterLabel = false;
      body = <ToggleControl node={node} disabled={disabled} callbacks={selectionCallbacks} />;
      break;
    case "select":
      body = (
        <SelectControl
          node={node}
          disabled={disabled}
          hasError={hasError}
          callbacks={selectionCallbacks}
        />
      );
      break;
    case "radio":
      body = <RadioControl node={node} disabled={disabled} callbacks={selectionCallbacks} />;
      break;
    case "multiSelect":
      body = (
        <MultiSelectControl
          node={node}
          disabled={disabled}
          hasError={hasError}
          callbacks={selectionCallbacks}
        />
      );
      break;
    case "tagsInput":
      body = (
        <TagsInputControl
          node={node}
          disabled={disabled}
          hasError={hasError}
          callbacks={collectionCallbacks}
        />
      );
      break;
    case "kvList":
      body = (
        <KvListControl
          node={node}
          disabled={disabled}
          pendingSecretJson={rctx.script.secretValues?.[node.key]}
          callbacks={collectionCallbacks}
        />
      );
      break;
    case "entityPicker":
      body = (
        <EntityPickerControl
          node={node}
          disabled={disabled}
          hasError={hasError}
          callbacks={collectionCallbacks}
        />
      );
      break;
    case "button":
      showOuterLabel = false;
      body = (
        <ActionButtonControl
          node={node}
          disabled={disabled}
          busy={rctx.inspector.busyControlId === node.id}
          callbacks={collectionCallbacks}
        />
      );
      break;
  }

  return (
    <div
      className={cn(
        "min-w-0 space-y-1",
        controlWidthClass(node.width),
        controlSpanClass(node.span),
      )}
    >
      {showOuterLabel && node.label ? (
        <LabelWithTooltip label={node.label} tooltip={node.tooltip} />
      ) : null}
      {body}
      {fieldErr ? (
        <p className="flex items-center gap-1 text-[11px] text-destructive">
          <AlertCircle className="size-3 shrink-0" />
          <span>{fieldErr}</span>
        </p>
      ) : fieldWarn ? (
        <p className="flex items-center gap-1 text-[11px] text-amber-600 dark:text-amber-400">
          <AlertTriangle className="size-3 shrink-0" />
          <span>{fieldWarn}</span>
        </p>
      ) : null}
    </div>
  );
}

function RowBlock({ node, rctx }: { node: UiRowNode; rctx: RenderContext }) {
  const gapClass = node.gap === "sm" ? "gap-2" : node.gap === "lg" ? "gap-4" : "gap-3";
  const alignClass =
    node.align === "start"
      ? "items-start"
      : node.align === "end"
        ? "items-end"
        : node.align === "stretch"
          ? "items-stretch"
          : "items-center";

  const itemsLayoutClass = (() => {
    if (node.layout === "inline") {
      return cn("flex flex-wrap", alignClass, gapClass);
    }
    if (node.layout === "split") {
      return cn("flex flex-wrap justify-between", alignClass, gapClass);
    }
    if (node.layout === "grid" || node.columns) {
      const cols = node.columns ?? Math.min(4, Math.max(1, node.items.length));
      const gridCols =
        cols === 1
          ? "grid-cols-1"
          : cols === 2
            ? "grid-cols-1 sm:grid-cols-2"
            : cols === 3
              ? "grid-cols-1 sm:grid-cols-3"
              : "grid-cols-1 sm:grid-cols-2 lg:grid-cols-4";
      return cn("grid", gridCols, alignClass, gapClass);
    }
    if (node.items.length <= 1) {
      return cn("flex flex-col", gapClass);
    }
    const allCompact = node.items.every(
      (i) =>
        i.kind === "button" ||
        i.kind === "badge" ||
        i.kind === "text" ||
        i.kind === "toggle" ||
        i.kind === "spacer",
    );
    if (allCompact) {
      return cn("flex flex-wrap", alignClass, gapClass);
    }
    const cols = Math.min(4, node.items.length);
    const gridCols =
      cols === 2
        ? "grid-cols-1 sm:grid-cols-2"
        : cols === 3
          ? "grid-cols-1 sm:grid-cols-3"
          : "grid-cols-1 sm:grid-cols-2 lg:grid-cols-4";
    return cn("grid", gridCols, alignClass, gapClass);
  })();

  return (
    <div className={cn("space-y-1.5", indentPaddingClass(node.indent))}>
      <div
        className={cn(
          node.label
            ? "grid grid-cols-1 gap-2 sm:grid-cols-[minmax(120px,160px)_1fr] sm:items-start sm:gap-3"
            : "",
        )}
      >
        {node.label ? (
          <div className="pt-1.5">
            <LabelWithTooltip label={node.label} tooltip={node.tooltip} />
          </div>
        ) : null}
        <div className="min-w-0 space-y-1">
          <div className={itemsLayoutClass}>
            {node.items.map((ctrl, i) => (
              <div
                key={
                  "key" in ctrl
                    ? `${ctrl.kind}:${ctrl.key}`
                    : ctrl.kind === "button"
                      ? `btn:${ctrl.id}`
                      : `${ctrl.kind}:${i}`
                }
                className={cn(
                  "min-w-0",
                  controlSpanClass(ctrl.span),
                  node.layout === "inline" && ctrl.kind === "spacer" && "flex-1",
                )}
              >
                {renderControlLeaf(ctrl, node.disabled, rctx)}
              </div>
            ))}
          </div>
          {node.description ? (
            <p className="text-[11px] text-muted-foreground">{node.description}</p>
          ) : null}
        </div>
      </div>
    </div>
  );
}

function TabsBlock({ node, rctx }: { node: UiTabsNode; rctx: RenderContext }) {
  const activePanel = node.tabs.find((tab) => tab.id === node.activeTab) ?? node.tabs[0] ?? null;

  return (
    <div className={cn("space-y-3", indentPaddingClass(node.indent))}>
      <div
        role="tablist"
        className={cn(
          "flex flex-wrap items-center gap-1",
          node.variant === "underline"
            ? "border-b border-border/70 pb-0"
            : "rounded-lg border border-border/80 bg-muted/40 p-0.5",
        )}
      >
        {node.tabs.map((tab) => {
          const active = tab.id === activePanel?.id;
          const Icon = resolveUiIcon(tab.icon);
          return (
            <button
              key={tab.id}
              type="button"
              role="tab"
              aria-selected={active}
              disabled={node.disabled || tab.disabled}
              onClick={() => {
                if (active) return;
                void rctx.inspector.dispatchTabChange(
                  node.id,
                  node.bindKey,
                  activePanel?.id ?? "",
                  tab.id,
                );
              }}
              className={cn(
                "inline-flex items-center gap-1.5 text-xs font-medium transition-all disabled:cursor-not-allowed disabled:opacity-50",
                node.variant === "underline"
                  ? cn(
                      "-mb-px border-b-2 px-3 py-2",
                      active
                        ? "border-primary text-foreground"
                        : "border-transparent text-muted-foreground hover:text-foreground",
                    )
                  : cn(
                      "h-7.5 rounded-md px-3",
                      active
                        ? "bg-background text-foreground shadow-xs"
                        : "text-muted-foreground hover:text-foreground",
                    ),
              )}
            >
              {Icon ? <Icon className="size-3.5 shrink-0" /> : null}
              <span>{tab.label}</span>
              {tab.badge ? (
                <Badge variant="secondary" className="mono h-4 px-1 text-[10px] font-normal">
                  {tab.badge}
                </Badge>
              ) : null}
            </button>
          );
        })}
      </div>

      {activePanel ? (
        <div
          className={cn(
            "space-y-3",
            node.variant === "boxed" && "rounded-xl border border-border/70 bg-background/50 p-3.5",
          )}
        >
          {activePanel.children.map((child, idx) => (
            <BlockRenderer key={`${activePanel.id}-${idx}`} block={child} rctx={rctx} />
          ))}
        </div>
      ) : null}
    </div>
  );
}

function RepeaterBlock({ node, rctx }: { node: UiRepeaterNode; rctx: RenderContext }) {
  const { t } = useTranslation();

  const currentArr = useMemo<JsonValue[]>(() => {
    const raw = getConfigPath(rctx.script.config, node.key);
    return Array.isArray(raw) ? raw : [];
  }, [rctx.script.config, node.key]);

  const mutateArray = (nextArr: JsonValue[]) => {
    void rctx.inspector.dispatchChange(node.key, currentArr, nextArr);
  };

  const handleAdd = () => {
    if (currentArr.length >= node.maxItems) return;
    const clone = structuredClone(node.defaultItem);
    mutateArray([...currentArr, clone]);
  };

  const handleRemove = (index: number) => {
    if (currentArr.length <= node.minItems) return;
    mutateArray(currentArr.filter((_, i) => i !== index));
  };

  const handleMove = (from: number, to: number) => {
    if (to < 0 || to >= currentArr.length || from === to) return;
    const next = [...currentArr];
    const [moved] = next.splice(from, 1);
    if (moved === undefined) return;
    next.splice(to, 0, moved);
    mutateArray(next);
  };

  const errMsg = rctx.errorByKey.get(node.key);

  return (
    <div className={cn("space-y-2.5", indentPaddingClass(node.indent))}>
      {node.label || node.description ? (
        <div className="flex flex-wrap items-center justify-between gap-2">
          <div>
            {node.label ? (
              <div className="text-xs font-medium text-foreground">{node.label}</div>
            ) : null}
            {node.description ? (
              <p className="text-[11px] text-muted-foreground">{node.description}</p>
            ) : null}
          </div>
          <Badge variant="secondary" className="mono text-[10px]">
            {node.items.length}
          </Badge>
        </div>
      ) : null}

      <div className="space-y-2">
        {node.items.map((item) => (
          <div
            key={`${node.key}[${item.index}]`}
            className="space-y-2.5 rounded-lg border border-border/75 bg-background/65 p-3"
          >
            <div className="flex items-center justify-between gap-2 border-b border-border/60 pb-1.5">
              <span className="text-[11px] font-medium text-muted-foreground">
                {node.itemLabel
                  ? `${node.itemLabel} #${item.index + 1}`
                  : `#${item.index + 1}`}
              </span>
              <div className="flex items-center gap-0.5">
                {node.reorderable ? (
                  <>
                    <Button
                      type="button"
                      variant="ghost"
                      size="icon"
                      disabled={node.disabled || item.index === 0}
                      className="size-6 text-muted-foreground hover:text-foreground"
                      aria-label={t("scriptInspector.moveUp")}
                      onClick={() => {
                        handleMove(item.index, item.index - 1);
                      }}
                    >
                      <ArrowUp className="size-3" />
                    </Button>
                    <Button
                      type="button"
                      variant="ghost"
                      size="icon"
                      disabled={node.disabled || item.index >= node.items.length - 1}
                      className="size-6 text-muted-foreground hover:text-foreground"
                      aria-label={t("scriptInspector.moveDown")}
                      onClick={() => {
                        handleMove(item.index, item.index + 1);
                      }}
                    >
                      <ArrowDown className="size-3" />
                    </Button>
                  </>
                ) : null}
                <Button
                  type="button"
                  variant="ghost"
                  size="icon"
                  disabled={node.disabled || node.items.length <= node.minItems}
                  className="size-6 text-muted-foreground hover:text-destructive"
                  aria-label={t("common.delete")}
                  onClick={() => {
                    handleRemove(item.index);
                  }}
                >
                  <Trash2 className="size-3" />
                </Button>
              </div>
            </div>
            <div className="space-y-2.5">
              {item.children.map((child, ci) => (
                <BlockRenderer
                  key={`${node.key}[${item.index}]-${ci}`}
                  block={child}
                  rctx={rctx}
                />
              ))}
            </div>
          </div>
        ))}
      </div>

      <Button
        type="button"
        variant="outline"
        size="sm"
        disabled={node.disabled || node.items.length >= node.maxItems}
        className="h-8 gap-1.5 border-dashed text-xs"
        onClick={handleAdd}
      >
        <Plus className="size-3.5" />
        <span>{node.addLabel ?? t("scriptInspector.repeaterAdd")}</span>
      </Button>

      {errMsg ? (
        <p className="flex items-center gap-1 text-[11px] text-destructive">
          <AlertCircle className="size-3 shrink-0" />
          <span>{errMsg}</span>
        </p>
      ) : null}
    </div>
  );
}

function BlockRenderer({ block, rctx }: { block: UiBlockNode; rctx: RenderContext }) {
  switch (block.kind) {
    case "row":
      return <RowBlock node={block} rctx={rctx} />;
    case "tabs":
      return <TabsBlock node={block} rctx={rctx} />;
    case "repeater":
      return <RepeaterBlock node={block} rctx={rctx} />;
    case "helpBox":
      return <HelpBoxBanner title={block.title} message={block.message} tone={block.tone} />;
    case "divider":
      return block.label ? (
        <div className="flex items-center gap-2 py-1">
          <Separator className="flex-1" />
          <span className="text-[11px] font-medium text-muted-foreground">{block.label}</span>
          <Separator className="flex-1" />
        </div>
      ) : (
        <Separator />
      );
    case "spacer":
      return (
        <div
          className={block.size === "sm" ? "h-1.5" : block.size === "lg" ? "h-5" : "h-3"}
        />
      );
  }
}

function InspectorGroupCard({
  group,
  rctx,
  groupMessages,
}: {
  group: UiGroupNode;
  rctx: RenderContext;
  groupMessages: { errors: InspectorFieldMessage[]; warnings: InspectorFieldMessage[] };
}) {
  const [open, setOpen] = useState(!group.defaultCollapsed);
  const Icon = resolveUiIcon(group.icon);

  const headerInner = (
    <div className="flex min-w-0 flex-1 items-center gap-2.5">
      {group.collapsible ? (
        <span className="text-muted-foreground">
          {open ? <ChevronDown className="size-3.5" /> : <ChevronRight className="size-3.5" />}
        </span>
      ) : null}
      {Icon ? <Icon className="size-4 shrink-0 text-primary" /> : null}
      <div className="min-w-0 flex-1 text-start">
        <div className="flex flex-wrap items-center gap-2">
          <span className="truncate text-xs font-semibold text-foreground">{group.title}</span>
          {group.badge ? (
            <Badge
              variant="outline"
              className={cn(
                "h-5 px-1.5 text-[10px] font-normal",
                badgeToneClasses(group.badge.tone),
              )}
            >
              {group.badge.text}
            </Badge>
          ) : null}
        </div>
        {group.description ? (
          <p className="truncate text-[11px] text-muted-foreground">{group.description}</p>
        ) : null}
      </div>
    </div>
  );

  const bodyContent = (
    <div
      className={cn(
        "space-y-3 border-t border-border/60 px-4 py-3.5",
        group.toggleKey && group.toggleValue === false && "opacity-60",
      )}
    >
      {groupMessages.errors.map((err, i) => (
        <HelpBoxBanner key={`ge-${i}`} message={err.message} tone="danger" />
      ))}
      {groupMessages.warnings.map((warn, i) => (
        <HelpBoxBanner key={`gw-${i}`} message={warn.message} tone="warning" />
      ))}
      {group.children.map((block, idx) => (
        <BlockRenderer key={`${group.id}-b-${idx}`} block={block} rctx={rctx} />
      ))}
    </div>
  );

  if (group.collapsible) {
    return (
      <Collapsible open={open} onOpenChange={setOpen}>
        <div className="overflow-hidden rounded-xl border border-border/80 bg-card/50 shadow-xs">
          <div className="flex items-center justify-between gap-3 px-4 py-2.5">
            <CollapsibleTrigger asChild>
              <button
                type="button"
                className="flex min-w-0 flex-1 items-center gap-2 text-start focus-visible:outline-none"
              >
                {headerInner}
              </button>
            </CollapsibleTrigger>
            {group.toggleKey ? (
              <Switch
                size="sm"
                checked={Boolean(group.toggleValue)}
                onCheckedChange={(checked) => {
                  void rctx.inspector.dispatchChange(
                    group.toggleKey as string,
                    Boolean(group.toggleValue),
                    checked,
                  );
                }}
              />
            ) : null}
          </div>
          <CollapsibleContent>{bodyContent}</CollapsibleContent>
        </div>
      </Collapsible>
    );
  }

  return (
    <div className="overflow-hidden rounded-xl border border-border/80 bg-card/50 shadow-xs">
      <div className="flex items-center justify-between gap-3 px-4 py-2.5">
        {headerInner}
        {group.toggleKey ? (
          <Switch
            size="sm"
            checked={Boolean(group.toggleValue)}
            onCheckedChange={(checked) => {
              void rctx.inspector.dispatchChange(
                group.toggleKey as string,
                Boolean(group.toggleValue),
                checked,
              );
            }}
          />
        ) : null}
      </div>
      {group.children.length > 0 ||
      groupMessages.errors.length > 0 ||
      groupMessages.warnings.length > 0
        ? bodyContent
        : null}
    </div>
  );
}

function InspectorModalDialog({
  modal,
  onClose,
}: {
  modal: UiModal | null;
  onClose: () => void;
}) {
  const { t } = useTranslation();
  if (!modal) return null;
  return (
    <Dialog
      open
      onOpenChange={(open) => {
        if (!open) onClose();
      }}
    >
      <DialogContent className="sm:max-w-lg">
        <DialogHeader>
          <DialogTitle className="text-sm">{modal.title}</DialogTitle>
          <DialogDescription className="sr-only">{modal.title}</DialogDescription>
        </DialogHeader>
        <pre
          className={cn(
            "max-h-[55vh] overflow-auto rounded-lg border border-border/80 bg-muted/40 p-3 text-xs whitespace-pre-wrap break-words",
            (modal.format === "json" || modal.format === "code") && "mono",
          )}
        >
          {modal.content}
        </pre>
        <DialogFooter>
          <Button
            type="button"
            variant="outline"
            size="sm"
            onClick={() => {
              void navigator.clipboard.writeText(modal.content);
              toast.success(t("common.copied"));
            }}
          >
            {t("common.copy")}
          </Button>
          <Button type="button" size="sm" onClick={onClose}>
            {t("common.close")}
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}

export function ScriptInspectorRenderer({
  scope,
  entityId,
  entityDraft,
  script,
  mode,
  compactHeader = false,
  onUpdateScript,
  onEditScript,
}: {
  scope: ScriptScope;
  entityId?: string;
  entityDraft?: InspectorEntityDraft;
  script: ScriptDraftItem;
  mode: "create" | "edit" | "preview";
  compactHeader?: boolean;
  onUpdateScript: (patch: Partial<ScriptDraftItem>) => void;
  onEditScript?: () => void;
}) {
  const { t } = useTranslation();
  const [pasteOpen, setPasteOpen] = useState(false);
  const [pasteText, setPasteText] = useState("");
  const [pasteErr, setPasteErr] = useState("");

  const inspector = useScriptInspector({
    scope,
    entityId,
    entityDraft,
    script,
    mode,
    onUpdateScript,
  });

  const { errorByKey, warningByKey, globalErrors, globalWarnings } = useMemo(() => {
    const eMap = new Map<string, string>();
    const wMap = new Map<string, string>();
    const gErr: InspectorFieldMessage[] = [];
    const gWarn: InspectorFieldMessage[] = [];
    for (const item of inspector.errors) {
      if (item.key) eMap.set(item.key, item.message);
      else if (!item.groupId) gErr.push(item);
    }
    for (const item of inspector.warnings) {
      if (item.key) wMap.set(item.key, item.message);
      else if (!item.groupId) gWarn.push(item);
    }
    return { errorByKey: eMap, warningByKey: wMap, globalErrors: gErr, globalWarnings: gWarn };
  }, [inspector.errors, inspector.warnings]);

  const rctx: RenderContext = {
    script,
    inspector,
    errorByKey,
    warningByKey,
  };

  const groups = inspector.tree?.groups ?? [];

  return (
    <TooltipProvider delayDuration={250}>
      <div className="space-y-3">
        {/* Unity-style Component Header Bar */}
        {!compactHeader ? (
          <div className="flex items-center justify-between gap-2 px-0.5">
            <div className="flex min-w-0 items-center gap-2">
              <SlidersHorizontal className="size-3.5 shrink-0 text-primary" />
              <span className="truncate text-xs font-semibold text-foreground">
                {script.name.trim() || script.slug}
              </span>
              <span className="mono hidden truncate text-[11px] text-muted-foreground sm:inline">
                {script.slug}
              </span>
              {inspector.loading ? (
                <RefreshCw className="size-3 animate-spin text-muted-foreground" />
              ) : null}
            </div>

            <div className="flex shrink-0 items-center gap-1">
              <Button
                type="button"
                variant="ghost"
                size="icon"
                className="size-7 text-muted-foreground hover:text-foreground"
                title={t("scriptInspector.refresh")}
                disabled={inspector.loading}
                onClick={() => {
                  void inspector.refresh();
                }}
              >
                <RefreshCw className={cn("size-3.5", inspector.loading && "animate-spin")} />
              </Button>

              <DropdownMenu modal={false}>
                <DropdownMenuTrigger asChild>
                  <Button
                    type="button"
                    variant="ghost"
                    size="icon"
                    className="size-7 text-muted-foreground hover:text-foreground"
                    aria-label={t("scriptInspector.moreActions")}
                  >
                    <MoreVertical className="size-3.5" />
                  </Button>
                </DropdownMenuTrigger>
                <DropdownMenuContent align="end" className="w-48 text-xs">
                  <DropdownMenuItem
                    onClick={() => {
                      void inspector.validate();
                    }}
                  >
                    <ShieldCheck className="me-2 size-3.5" />
                    {t("scriptInspector.validateConfig")}
                  </DropdownMenuItem>
                  <DropdownMenuItem
                    onClick={() => {
                      void inspector.reset();
                    }}
                  >
                    <RotateCcw className="me-2 size-3.5" />
                    {t("scriptInspector.resetDefaults")}
                  </DropdownMenuItem>
                  <DropdownMenuSeparator />
                  <DropdownMenuItem
                    onClick={() => {
                      void navigator.clipboard.writeText(
                        JSON.stringify(script.config ?? {}, null, 2),
                      );
                      toast.success(t("scriptInspector.copiedConfig"));
                    }}
                  >
                    <ClipboardCopy className="me-2 size-3.5" />
                    {t("scriptInspector.copyConfigJson")}
                  </DropdownMenuItem>
                  <DropdownMenuItem
                    onClick={() => {
                      setPasteText(JSON.stringify(script.config ?? {}, null, 2));
                      setPasteErr("");
                      setPasteOpen(true);
                    }}
                  >
                    <ClipboardPaste className="me-2 size-3.5" />
                    {t("scriptInspector.pasteConfigJson")}
                  </DropdownMenuItem>
                  {onEditScript ? (
                    <>
                      <DropdownMenuSeparator />
                      <DropdownMenuItem onClick={onEditScript}>
                        <Code2 className="me-2 size-3.5" />
                        {t("scriptInspector.editScript")}
                      </DropdownMenuItem>
                    </>
                  ) : null}
                </DropdownMenuContent>
              </DropdownMenu>
            </div>
          </div>
        ) : null}

        {inspector.runtimeError ? (
          <HelpBoxBanner
            title={t("scriptInspector.renderErrorTitle")}
            message={inspector.runtimeError}
            tone="danger"
          />
        ) : null}

        {globalErrors.map((err, i) => (
          <HelpBoxBanner key={`ge-top-${i}`} message={err.message} tone="danger" />
        ))}
        {globalWarnings.map((warn, i) => (
          <HelpBoxBanner key={`gw-top-${i}`} message={warn.message} tone="warning" />
        ))}

        {inspector.loading && !inspector.tree ? (
          <div className="space-y-2.5">
            <Skeleton className="h-24 w-full rounded-xl" />
          </div>
        ) : groups.length === 0 && !inspector.runtimeError ? (
          <div className="rounded-xl border border-dashed border-border/80 bg-muted/20 px-4 py-5 text-center text-xs text-muted-foreground">
            {t("scriptInspector.emptyGroups")}
          </div>
        ) : (
          <div className="space-y-3">
            {groups.map((group) => (
              <InspectorGroupCard
                key={group.id}
                group={group}
                rctx={rctx}
                groupMessages={{
                  errors: inspector.errors.filter((e) => !e.key && e.groupId === group.id),
                  warnings: inspector.warnings.filter((w) => !w.key && w.groupId === group.id),
                }}
              />
            ))}
          </div>
        )}
      </div>

      <InspectorModalDialog modal={inspector.modal} onClose={inspector.closeModal} />

      <Dialog open={pasteOpen} onOpenChange={setPasteOpen}>
        <DialogContent className="sm:max-w-md">
          <DialogHeader>
            <DialogTitle className="text-sm">{t("scriptInspector.pasteConfigJson")}</DialogTitle>
            <DialogDescription className="text-xs">
              {t("scriptInspector.pasteConfigDesc")}
            </DialogDescription>
          </DialogHeader>
          <div className="space-y-2">
            <Textarea
              rows={8}
              value={pasteText}
              onChange={(e) => {
                setPasteText(e.target.value);
                setPasteErr("");
              }}
              className="mono text-xs"
            />
            {pasteErr ? <p className="text-xs text-destructive">{pasteErr}</p> : null}
          </div>
          <DialogFooter>
            <Button
              type="button"
              variant="outline"
              size="sm"
              onClick={() => {
                setPasteOpen(false);
              }}
            >
              {t("common.cancel")}
            </Button>
            <Button
              type="button"
              size="sm"
              onClick={() => {
                try {
                  const parsed = JSON.parse(pasteText.trim() || "{}") as unknown;
                  if (!parsed || typeof parsed !== "object" || Array.isArray(parsed)) {
                    setPasteErr(t("scriptInspector.pasteMustBeObject"));
                    return;
                  }
                  setPasteOpen(false);
                  void inspector.replaceConfig(parsed as JsonObject);
                  toast.success(t("scriptInspector.pastedConfig"));
                } catch {
                  setPasteErr(t("scriptInspector.invalidJson"));
                }
              }}
            >
              {t("scriptInspector.applyJson")}
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>
    </TooltipProvider>
  );
}

/**
 * Renders every enabled script with `onInspector` inside an entity's Properties pane.
 */
export function EntityScriptsInspectorSection({
  scope,
  entityId,
  entityDraft,
  scripts,
  mode,
  onUpdateScript,
  onEditScript,
}: {
  scope: ScriptScope;
  entityId?: string;
  entityDraft?: InspectorEntityDraft;
  scripts: ScriptDraftItem[];
  mode: "create" | "edit";
  onUpdateScript: (idx: number, patch: Partial<ScriptDraftItem>) => void;
  onEditScript?: (idx: number) => void;
}) {
  const inspectorTargets = useMemo(
    () =>
      scripts
        .map((script, index) => ({ script, index }))
        .filter(
          ({ script }) =>
            script.enabled && scriptHasInspectorSource(script.code, script.hasInspector),
        ),
    [scripts],
  );

  if (inspectorTargets.length === 0) return null;

  return (
    <div className="space-y-4">
      {inspectorTargets.map(({ script, index }) => (
        <ScriptInspectorRenderer
          key={script.clientKey}
          scope={scope}
          entityId={entityId}
          entityDraft={entityDraft}
          script={script}
          mode={mode}
          onUpdateScript={(patch) => {
            onUpdateScript(index, patch);
          }}
          onEditScript={onEditScript ? () => { onEditScript(index); } : undefined}
        />
      ))}
    </div>
  );
}

/**
 * Collapsible right-side Live Inspector Preview drawer embedded in Scripts workspaces.
 */
export function ScriptInspectorPreviewDrawer({
  scope,
  entityId,
  entityDraft,
  script,
  onUpdateScript,
  onClose,
}: {
  scope: ScriptScope;
  entityId?: string;
  entityDraft?: InspectorEntityDraft;
  script: ScriptDraftItem;
  onUpdateScript: (patch: Partial<ScriptDraftItem>) => void;
  onClose: () => void;
}) {
  const { t } = useTranslation();
  const [showJson, setShowJson] = useState(false);
  const hasInspector = scriptHasInspectorSource(script.code, script.hasInspector);

  return (
    <aside className="flex min-h-0 w-full shrink-0 flex-col border-t border-border/80 bg-muted/15 lg:w-[370px] lg:border-s lg:border-t-0">
      <div className="flex items-center justify-between gap-2 border-b border-border/70 px-3.5 py-2.5">
        <div className="flex items-center gap-2">
          <Eye className="size-3.5 text-primary" />
          <span className="text-xs font-semibold text-foreground">
            {t("scriptInspector.previewTitle")}
          </span>
        </div>
        <div className="flex items-center gap-1">
          <Button
            type="button"
            variant={showJson ? "secondary" : "ghost"}
            size="sm"
            className="h-7 px-2 text-[11px]"
            onClick={() => {
              setShowJson((v) => !v);
            }}
          >
            JSON
          </Button>
          <Button
            type="button"
            variant="ghost"
            size="icon"
            className="size-7 text-muted-foreground hover:text-foreground"
            aria-label={t("common.close")}
            onClick={onClose}
          >
            <X className="size-3.5" />
          </Button>
        </div>
      </div>

      <div className="min-h-0 flex-1 space-y-3 overflow-y-auto p-3.5">
        {!hasInspector ? (
          <div className="rounded-xl border border-dashed border-border/80 bg-background/50 p-5 text-center text-xs text-muted-foreground">
            {t("scriptInspector.noInspectorInScript")}
          </div>
        ) : (
          <>
            <ScriptInspectorRenderer
              key={`${script.clientKey}:preview`}
              scope={scope}
              entityId={entityId}
              entityDraft={entityDraft}
              script={script}
              mode="preview"
              onUpdateScript={onUpdateScript}
            />
            {showJson ? (
              <div className="space-y-1.5 rounded-xl border border-border/80 bg-background/70 p-3">
                <div className="flex items-center justify-between text-[11px] font-medium text-muted-foreground">
                  <span>{t("scriptInspector.configSnapshot")}</span>
                  <span className="mono">v{script.configVersion ?? 1}</span>
                </div>
                <pre className="mono max-h-48 overflow-auto text-[11px] text-foreground">
                  {JSON.stringify(script.config ?? {}, null, 2)}
                </pre>
              </div>
            ) : null}
          </>
        )}
      </div>
    </aside>
  );
}
