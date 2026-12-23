import { useMemo, useRef, useState, type RefObject } from "react";
import { useTranslation } from "react-i18next";
import { Link } from "react-router";
import {
  HeartPulse,
  ArrowRight,
  Boxes,
  Check,
  Code2,
  Copy,
  Pencil,
  RefreshCw,
  Route as RouteIcon,
  Search,
  Terminal,
  X,
} from "lucide-react";
import { toast } from "sonner";
import { cn } from "@/lib/utils";
import { LobeIcon } from "@/components/lobe-icon";
import { Switch } from "@/components/ui/switch";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { Popover, PopoverAnchor, PopoverContent } from "@/components/ui/popover";
import { inferPreviewIcon } from "../icon-utils";
import {
  buildCurlExample,
  buildProjectEndpointPath,
  buildProjectEndpointUrl,
  MODEL_TYPE_LIST,
  MODEL_TYPE_META,
  normalizeModelType,
} from "../model-types";
import {
  catalogPath,
  type CatalogResource,
  type DeclarativeRouteConfig,
  type ModelType,
  type NamedItem,
  type ParentItem,
  type ScriptDraftItem,
  type ScriptScope,
} from "../types";
import { EntityScriptsInspectorSection } from "@/features/script-inspector";
import { IconPickerPopover } from "./icon-picker-popover";
import { ModelTypeBadge, ModelTypeHorizontalTabs } from "./model-type-tabs";
import { ProjectEndpointsCard } from "./project-endpoints-card";
import { RouteConfigEditor } from "./route-config-editor";

export interface CatalogFormState {
  id: string;
  slug: string;
  name: string;
  icon: string;
  enabled: boolean;
  parentId: string;
  modelType: ModelType;
  routeModelType: ModelType | null;
  allowedModelTypes: ModelType[];
  routeConfig: DeclarativeRouteConfig | null;
  apiKey: string;
  clearApiKey: boolean;
  hasApiKey: boolean;
  healthCheckEnabled: boolean;
  healthCheckModelId: string;
  previousApiKeyExpiresAt?: string | null;
  expectedRevision?: number;
}

export interface PropertyFieldErrors {
  name?: string;
  slug?: string;
  parentId?: string;
  apiKey?: string;
  healthCheckModelId?: string;
}

interface CatalogPropertiesPaneProps {
  resource: CatalogResource;
  mode: "create" | "edit";
  form: CatalogFormState;
  errors: PropertyFieldErrors;
  parentChoices: ParentItem[];
  parentSummary?: {
    slug: string;
    name: string;
    icon: string;
  } | null;
  childItems: NamedItem[];
  position: number | null;
  scriptCount: number;
  derivedHooks: string[];
  derivedTags: string[];
  scope?: ScriptScope;
  scripts?: ScriptDraftItem[];
  nameInputRef: RefObject<HTMLInputElement | null>;
  slugInputRef: RefObject<HTMLInputElement | null>;
  apiKeyInputRef: RefObject<HTMLInputElement | null>;
  onChange: (patch: Partial<CatalogFormState>) => void;
  onGenerateProjectKey: () => void;
  onOpenScripts: () => void;
  onExportRouteScript?: (tsCode: string) => void;
  onUpdateScript?: (idx: number, patch: Partial<ScriptDraftItem>) => void;
  onEditScript?: (idx: number) => void;
}

function slugPlaceholderKey(resource: CatalogResource) {
  switch (resource) {
    case "projects":
      return "catalogExtras.properties.slugPlaceholders.projects" as const;
    case "provider-models":
    case "project-models":
      return "catalogExtras.properties.slugPlaceholders.models" as const;
    case "providers":
      return "catalogExtras.properties.slugPlaceholders.providers" as const;
    case "routes":
      return "catalogExtras.properties.slugPlaceholders.routes" as const;
  }
}

function namePlaceholderKey(resource: CatalogResource) {
  return `catalogExtras.properties.namePlaceholders.${resource}` as const;
}

function ParentSearchCombobox({
  label,
  placeholder,
  value,
  options,
  error,
  disabled = false,
  onSelect,
}: {
  label: string;
  placeholder: string;
  value: string;
  options: NamedItem[];
  error?: string;
  disabled?: boolean;
  onSelect: (id: string) => void;
}) {
  const { t } = useTranslation();
  const [open, setOpen] = useState(false);
  const [query, setQuery] = useState("");
  const [highlightIndex, setHighlightIndex] = useState(0);
  const containerRef = useRef<HTMLDivElement>(null);
  const inputRef = useRef<HTMLInputElement>(null);

  const selected = useMemo(
    () => options.find((item) => item.id === value) ?? null,
    [options, value],
  );

  const filtered = useMemo(() => {
    const q = query.trim().toLowerCase();
    if (!q) return options;
    return options.filter(
      (item) =>
        item.name.toLowerCase().includes(q) ||
        item.slug.toLowerCase().includes(q),
    );
  }, [options, query]);

  const inputDisplayValue = open ? query : selected ? selected.name || selected.slug : "";

  function commitSelection(item: NamedItem) {
    onSelect(item.id);
    setQuery("");
    setOpen(false);
    inputRef.current?.blur();
  }

  return (
    <Popover
      open={open}
      onOpenChange={(nextOpen) => {
        setOpen(nextOpen);
        if (!nextOpen) {
          setQuery("");
        }
      }}
    >
      <div ref={containerRef} className="relative">
        <PopoverAnchor asChild>
          <div
            className={cn(
              "flex h-9 w-full items-center gap-2 rounded-lg border bg-background/85 px-3 transition-colors focus-within:border-ring focus-within:ring-2 focus-within:ring-ring/20",
              error ? "border-destructive" : "border-input",
            )}
          >
            {selected && !open ? (
              <LobeIcon slug={selected.icon ?? ""} label={selected.name || selected.slug} size={18} />
            ) : (
              <Search className="size-3.5 shrink-0 text-muted-foreground" />
            )}

            <input
              ref={inputRef}
              id="catalog-prop-parent"
              type="text"
              role="combobox"
              aria-label={label}
              aria-expanded={open}
              aria-autocomplete="list"
              value={inputDisplayValue}
              placeholder={placeholder}
              disabled={disabled}
              onFocus={() => {
                if (disabled) return;
                setOpen(true);
                setQuery("");
                setHighlightIndex(0);
              }}
              onChange={(e) => {
                setOpen(true);
                setQuery(e.target.value);
                setHighlightIndex(0);
              }}
              onKeyDown={(e) => {
                if (e.key === "Escape") {
                  e.stopPropagation();
                  setOpen(false);
                  setQuery("");
                  inputRef.current?.blur();
                } else if (e.key === "ArrowDown") {
                  e.preventDefault();
                  setOpen(true);
                  setHighlightIndex((i) => Math.min(Math.max(0, filtered.length - 1), i + 1));
                } else if (e.key === "ArrowUp") {
                  e.preventDefault();
                  setHighlightIndex((i) => Math.max(0, i - 1));
                } else if (e.key === "Enter" && open) {
                  e.preventDefault();
                  const target = filtered[highlightIndex];
                  if (target) {
                    commitSelection(target);
                  }
                }
              }}
              className="min-w-0 flex-1 bg-transparent text-sm text-foreground placeholder:text-muted-foreground/70 focus:outline-none"
            />

            {selected && !open ? (
              <span className="mono hidden shrink-0 text-xs text-muted-foreground sm:inline">
                {selected.slug}
              </span>
            ) : null}

            {value || query ? (
              <button
                type="button"
                disabled={disabled}
                aria-label={t("catalogExtras.properties.clearSelection")}
                onMouseDown={(e) => {
                  e.preventDefault();
                }}
                onClick={() => {
                  onSelect("");
                  setQuery("");
                  setOpen(true);
                  inputRef.current?.focus();
                }}
                className="rounded p-0.5 text-muted-foreground hover:text-foreground"
              >
                <X className="size-3.5" />
              </button>
            ) : null}
          </div>
        </PopoverAnchor>

        <PopoverContent
          align="start"
          sideOffset={6}
          onOpenAutoFocus={(e) => {
            e.preventDefault();
          }}
          onInteractOutside={(e) => {
            if (containerRef.current?.contains(e.target as Node | null)) {
              e.preventDefault();
            }
          }}
          className="max-h-56 w-(--radix-popover-trigger-width) overflow-y-auto rounded-xl border border-border/80 bg-popover p-1 shadow-xl"
        >
          <div role="listbox">
            {filtered.length === 0 ? (
              <div className="px-3 py-4 text-center text-xs text-muted-foreground">{t("catalogExtras.properties.noMatches")}</div>
            ) : (
              filtered.map((item, idx) => {
                const isSelected = item.id === value;
                const isHighlighted = idx === highlightIndex;
                return (
                  <button
                    key={item.id}
                    type="button"
                    role="option"
                    aria-selected={isSelected}
                    onMouseDown={(e) => {
                      e.preventDefault();
                    }}
                    onMouseEnter={() => {
                      setHighlightIndex(idx);
                    }}
                    onClick={() => {
                      commitSelection(item);
                    }}
                    className={cn(
                      "flex w-full items-center gap-2.5 rounded-lg px-2.5 py-2 text-start text-sm transition-colors",
                      isHighlighted
                        ? "bg-accent text-accent-foreground"
                        : "text-foreground hover:bg-accent/60",
                    )}
                  >
                    <LobeIcon slug={item.icon ?? ""} label={item.name || item.slug} size={18} />
                    <span className="truncate font-medium">{item.name || item.slug}{item.enabled === false ? t("catalogExtras.properties.disabledSuffix") : ""}</span>
                    <span className="mono truncate text-xs text-muted-foreground">{item.slug}</span>
                    {isSelected ? (
                      <Check className="ms-auto size-3.5 shrink-0 text-primary" />
                    ) : null}
                  </button>
                );
              })
            )}
          </div>
        </PopoverContent>

        {error ? <p className="mt-1.5 text-xs text-destructive">{error}</p> : null}
      </div>
    </Popover>
  );
}

function formatExpiryTime(iso?: string | null): string | null {
  if (!iso) return null;
  const date = new Date(iso);
  if (Number.isNaN(date.getTime()) || date.getTime() <= Date.now()) {
    return null;
  }
  return date.toLocaleTimeString([], { hour: "2-digit", minute: "2-digit", second: "2-digit" });
}

export function CatalogPropertiesPane({
  resource,
  mode,
  form,
  errors,
  parentChoices,
  parentSummary,
  childItems,
  position,
  scriptCount,
  derivedHooks,
  derivedTags,
  scope,
  scripts,
  nameInputRef,
  slugInputRef,
  apiKeyInputRef,
  onChange,
  onGenerateProjectKey,
  onOpenScripts,
  onExportRouteScript,
  onUpdateScript,
  onEditScript,
}: CatalogPropertiesPaneProps) {
  const { t } = useTranslation();
  const [copiedKey, setCopiedKey] = useState(false);
  const [copiedModelEndpoint, setCopiedModelEndpoint] = useState<"url" | "curl" | null>(null);
  const [childTypeFilter, setChildTypeFilter] = useState<string>("");

  const selectedParent =
    parentChoices.find((item) => item.id === form.parentId) ?? null;
  const parentIcon = parentSummary?.icon || selectedParent?.icon || "";
  const previewIcon = inferPreviewIcon(resource, form.slug, form.name, parentIcon);
  const effectiveIcon = form.icon.trim() || previewIcon;

  const parentSlugForModel = parentSummary?.slug || selectedParent?.slug || "{project}";
  const callModelEndpointPath = buildProjectEndpointPath(parentSlugForModel, form.modelType);
  const callModelEndpointUrl = buildProjectEndpointUrl(parentSlugForModel, form.modelType);
  const graceExpiryLabel = formatExpiryTime(form.previousApiKeyExpiresAt);

  const childModelTypesPresent = useMemo(() => {
    const counts = new Map<ModelType, number>();
    for (const child of childItems) {
      const mt = normalizeModelType(child.modelType);
      counts.set(mt, (counts.get(mt) ?? 0) + 1);
    }
    return MODEL_TYPE_LIST.filter((mt) => (counts.get(mt) ?? 0) > 0).map((mt) => ({
      type: mt,
      count: counts.get(mt) ?? 0,
    }));
  }, [childItems]);

  const filteredChildItems = useMemo(() => {
    if (!childTypeFilter) return childItems;
    return childItems.filter((child) => normalizeModelType(child.modelType) === childTypeFilter);
  }, [childItems, childTypeFilter]);

  const chatProbeModels = useMemo(
    () => childItems.filter((c) => normalizeModelType(c.modelType) === "chat"),
    [childItems],
  );
  const hasEnabledChatModel = useMemo(
    () => chatProbeModels.some((c) => c.enabled !== false),
    [chatProbeModels],
  );

  return (
    <div className="mx-auto w-full max-w-3xl space-y-4">
      {/* Top Identity Capsule: Icon + Name + Slug */}
      <section
        aria-label={t("catalogExtras.properties.identityAria")}
        className="rounded-xl border border-border/80 bg-card/60 p-3.5 shadow-xs"
      >
        <div className="grid grid-cols-1 gap-3 sm:grid-cols-[auto_1fr_1fr] sm:items-stretch">
          {/* Box 1: Icon Trigger */}
          <div className="flex items-center gap-3 sm:block">
            <IconPickerPopover
              value={form.icon}
              previewSlug={previewIcon}
              onSelect={(slug) => {
                onChange({ icon: slug });
              }}
            >
              <button
                type="button"
                title={
                  form.icon.trim()
                    ? t("catalogExtras.properties.iconTitleSelected", { slug: form.icon.trim() })
                    : previewIcon
                      ? t("catalogExtras.properties.iconTitleInferred", { slug: previewIcon })
                      : t("catalogExtras.properties.iconSelect")
                }
                className="group relative flex size-[54px] shrink-0 items-center justify-center rounded-xl border border-border/80 bg-background/90 transition-colors hover:border-primary/60 hover:bg-accent/40 focus-visible:ring-2 focus-visible:ring-ring focus-visible:outline-none"
              >
                <LobeIcon
                  slug={effectiveIcon}
                  label={form.name || form.slug || "M"}
                  size={28}
                />
                <span className="absolute end-1 bottom-1 flex size-4 items-center justify-center rounded-md bg-background/90 text-muted-foreground opacity-0 ring-1 ring-border/70 transition-opacity group-hover:opacity-100 group-focus-visible:opacity-100">
                  <Pencil className="size-2.5" />
                </span>
              </button>
            </IconPickerPopover>
            <div className="text-xs text-muted-foreground sm:hidden">
              <div className="font-medium text-foreground">{t("catalogExtras.properties.icon")}</div>
              <div className="mono text-[11px]">{effectiveIcon || t("catalogExtras.properties.iconSelect")}</div>
            </div>
          </div>

          {/* Box 2: Display Name */}
          <div
            className={cn(
              "flex flex-col justify-center rounded-xl border bg-background/85 px-3 py-1.5 transition-colors focus-within:border-ring focus-within:ring-2 focus-within:ring-ring/20",
              errors.name ? "border-destructive/80" : "border-border/80",
            )}
          >
            <Label
              htmlFor="catalog-prop-name"
              className="text-[11px] font-medium text-muted-foreground"
            >
              {t("catalogExtras.properties.name")}
            </Label>
            <input
              ref={nameInputRef}
              id="catalog-prop-name"
              type="text"
              value={form.name}
              placeholder={t(namePlaceholderKey(resource))}
              onChange={(e) => {
                onChange({ name: e.target.value });
              }}
              className="mt-0.5 w-full bg-transparent text-sm font-medium text-foreground placeholder:text-muted-foreground/60 focus:outline-none"
            />
            {errors.name ? (
              <p className="mt-0.5 text-[11px] text-destructive">{errors.name}</p>
            ) : null}
          </div>

          {/* Box 3: Slug */}
          <div
            className={cn(
              "flex flex-col justify-center rounded-xl border bg-background/85 px-3 py-1.5 transition-colors focus-within:border-ring focus-within:ring-2 focus-within:ring-ring/20",
              errors.slug ? "border-destructive/80" : "border-border/80",
            )}
          >
            <Label
              htmlFor="catalog-prop-slug"
              className="text-[11px] font-medium text-muted-foreground"
            >
              {t("catalogExtras.properties.slug")}
            </Label>
            <input
              ref={slugInputRef}
              id="catalog-prop-slug"
              type="text"
              value={form.slug}
              placeholder={t(slugPlaceholderKey(resource))}
              onChange={(e) => {
                onChange({ slug: e.target.value });
              }}
              className="mono mt-0.5 w-full bg-transparent text-sm text-foreground placeholder:text-muted-foreground/60 focus:outline-none"
            />
            {errors.slug ? (
              <p className="mt-0.5 text-[11px] text-destructive">{errors.slug}</p>
            ) : null}
          </div>
        </div>
      </section>

      {/* Model Type Horizontal Tabs (provider-models / project-models) */}
      {(resource === "provider-models" || resource === "project-models") && (
        <section className="space-y-2.5 rounded-xl border border-border/80 bg-card/40 p-4">
          <Label className="text-xs font-medium text-muted-foreground">
            {t("catalog.columns.modelType")}
          </Label>
          <ModelTypeHorizontalTabs
            value={form.modelType}
            onChange={(nextType) => {
              if (nextType) onChange({ modelType: nextType });
            }}
          />
          {resource === "project-models" ? (
            <div className="rounded-lg border border-border/70 bg-background/75 p-2.5">
              <div className="flex flex-wrap items-center justify-between gap-2">
                <div className="flex min-w-0 items-center gap-1.5">
                  <Badge variant="outline" className="mono px-1.5 py-0 text-[10px] font-semibold">
                    POST
                  </Badge>
                  <code className="mono truncate text-xs text-foreground">
                    {callModelEndpointPath}
                  </code>
                </div>
                <div className="flex shrink-0 items-center gap-1">
                  <Button
                    type="button"
                    variant="ghost"
                    size="sm"
                    className="h-6.5 gap-1 px-2 text-[11px]"
                    onClick={() => {
                      void navigator.clipboard.writeText(callModelEndpointUrl);
                      setCopiedModelEndpoint("url");
                      toast.success(
                        t("catalogExtras.endpoints.copiedEndpointUrl", {
                          path: callModelEndpointPath,
                        }),
                      );
                      window.setTimeout(() => {
                        setCopiedModelEndpoint(null);
                      }, 1500);
                    }}
                  >
                    {copiedModelEndpoint === "url" ? (
                      <Check className="size-3 text-emerald-500" />
                    ) : (
                      <Copy className="size-3" />
                    )}
                    <span>URL</span>
                  </Button>
                  <Button
                    type="button"
                    variant="ghost"
                    size="sm"
                    className="h-6.5 gap-1 px-2 text-[11px]"
                    onClick={() => {
                      const snippet = buildCurlExample(
                        parentSlugForModel,
                        form.modelType,
                        form.slug.trim() || "my-model",
                      );
                      void navigator.clipboard.writeText(snippet);
                      setCopiedModelEndpoint("curl");
                      toast.success(
                        t("catalogExtras.endpoints.copiedCurl", {
                          type: t(`catalogExtras.modelTypes.labels.${form.modelType}` as never),
                        }),
                      );
                      window.setTimeout(() => {
                        setCopiedModelEndpoint(null);
                      }, 1500);
                    }}
                  >
                    {copiedModelEndpoint === "curl" ? (
                      <Check className="size-3 text-emerald-500" />
                    ) : (
                      <Terminal className="size-3" />
                    )}
                    <span>cURL</span>
                  </Button>
                </div>
              </div>
            </div>
          ) : null}
        </section>
      )}

      {/* Parent Selection Card (provider-models / project-models) */}
      {(resource === "provider-models" || resource === "project-models") && (
        <section className="space-y-2 rounded-xl border border-border/80 bg-card/40 p-4">
          <Label htmlFor="catalog-prop-parent" className="text-xs font-medium text-muted-foreground">
            {resource === "provider-models" ? t("catalogExtras.properties.parentProvider") : t("catalogExtras.properties.parentProject")}
          </Label>

          {mode === "create" ? (
            <ParentSearchCombobox
              label={resource === "provider-models" ? t("catalogExtras.properties.parentProvider") : t("catalogExtras.properties.parentProject")}
              placeholder={
                resource === "provider-models"
                  ? t("catalogExtras.properties.searchProvider")
                  : t("catalogExtras.properties.searchProject")
              }
              value={form.parentId}
              options={parentChoices}
              error={errors.parentId}
              onSelect={(id) => {
                onChange({ parentId: id });
              }}
            />
          ) : (
            <div className="flex items-center gap-3 rounded-lg border border-border/70 bg-background/70 px-3 py-2">
              <LobeIcon
                slug={parentSummary?.icon || selectedParent?.icon || ""}
                label={parentSummary?.name || selectedParent?.name || form.parentId}
                size={20}
              />
              <div className="flex min-w-0 flex-1 items-baseline gap-2">
                <span className="truncate text-sm font-medium">
                  {parentSummary?.name || selectedParent?.name || t("catalogExtras.properties.unknown")}
                </span>
                <span className="mono truncate text-xs text-muted-foreground">
                  {parentSummary?.slug || selectedParent?.slug || "—"}
                </span>
              </div>
            </div>
          )}
        </section>
      )}

      {/* Provider Credentials Card (Plaintext editable, unified style) */}
      {resource === "providers" && (
        <section className="space-y-2 rounded-xl border border-border/80 bg-card/40 p-4">
          <Label htmlFor="catalog-provider-key" className="text-xs font-medium text-muted-foreground">
            API Key
          </Label>
          <div className="flex items-center gap-2">
            <Input
              id="catalog-provider-key"
              type="text"
              className="mono h-9 flex-1 rounded-lg bg-background/85 text-xs"
              placeholder={t("catalogExtras.properties.apiKeyOptionalPlaceholder")}
              value={form.apiKey}
              onChange={(e) => {
                onChange({ apiKey: e.target.value, clearApiKey: false });
              }}
            />
            <Button
              type="button"
              variant="outline"
              size="sm"
              className="h-9 shrink-0 gap-1.5 rounded-lg px-3"
              disabled={!form.apiKey.trim()}
              onClick={() => {
                void navigator.clipboard.writeText(form.apiKey);
                setCopiedKey(true);
                toast.success(t("catalogExtras.properties.copiedApiKey"));
                setTimeout(() => {
                  setCopiedKey(false);
                }, 1500);
              }}
            >
              {copiedKey ? <Check className="size-3.5" /> : <Copy className="size-3.5" />}
              <span>{copiedKey ? t("common.copied") : t("common.copy")}</span>
            </Button>
          </div>
        </section>
      )}

      {/* Project Multi-Model Gateway Endpoints & API Key Card */}
      {resource === "projects" && (
        <section className="space-y-4 rounded-xl border border-border/80 bg-card/40 p-4">
          <ProjectEndpointsCard
            mode={mode}
            projectId={form.id}
            projectSlug={form.slug}
            apiKey={form.apiKey}
            callModels={childItems}
            allowedModelTypes={form.allowedModelTypes}
            onChangeAllowedTypes={(nextTypes) => {
              onChange({ allowedModelTypes: nextTypes });
            }}
          />

          <div className="space-y-1.5 border-t border-border/70 pt-3.5">
            <div className="flex items-center justify-between">
              <Label htmlFor="catalog-project-key" className="text-xs font-medium text-muted-foreground">
                API Key
              </Label>
              {errors.apiKey ? (
                <span className="text-xs text-destructive">{errors.apiKey}</span>
              ) : null}
            </div>
            <div className="flex flex-col gap-2 sm:flex-row sm:items-center">
              <Input
                ref={apiKeyInputRef}
                id="catalog-project-key"
                className={cn(
                  "mono h-9 flex-1 rounded-lg bg-background/85 text-xs",
                  errors.apiKey && "border-destructive",
                )}
                value={form.apiKey}
                onChange={(e) => {
                  onChange({ apiKey: e.target.value });
                }}
              />
              <div className="flex shrink-0 items-center gap-2">
                <Button
                  type="button"
                  variant="outline"
                  size="sm"
                  className="h-9 gap-1.5 rounded-lg px-3"
                  onClick={onGenerateProjectKey}
                >
                  <RefreshCw className="size-3.5" />
                  <span>{mode === "create" ? t("catalogExtras.properties.random") : t("catalogExtras.properties.rotate")}</span>
                </Button>
                <Button
                  type="button"
                  variant="outline"
                  size="sm"
                  className="h-9 gap-1.5 rounded-lg px-3"
                  disabled={!form.apiKey.trim()}
                  onClick={() => {
                    void navigator.clipboard.writeText(form.apiKey);
                    setCopiedKey(true);
                    toast.success(t("catalogExtras.properties.copiedApiKey"));
                    setTimeout(() => {
                      setCopiedKey(false);
                    }, 1500);
                  }}
                >
                  {copiedKey ? <Check className="size-3.5" /> : <Copy className="size-3.5" />}
                  <span>{copiedKey ? t("common.copied") : t("common.copy")}</span>
                </Button>
              </div>
            </div>
            {mode === "edit" ? (
              <p className="text-[11px] text-muted-foreground">
                {t("catalogExtras.properties.graceNote")}
                {graceExpiryLabel ? t("catalogExtras.properties.graceExpiry", { time: graceExpiryLabel }) : ""}
              </p>
            ) : null}
          </div>
        </section>
      )}

      {/* Route Model Type Scope & Visual Declarative Editor */}
      {resource === "routes" && (
        <>
          <section className="space-y-2.5 rounded-xl border border-border/80 bg-card/40 p-4">
            <Label className="text-xs font-medium text-muted-foreground">
              {t("catalogExtras.routeConfig.scopeLabel")}
            </Label>
            <ModelTypeHorizontalTabs
              value={form.routeModelType}
              includeGlobal
              onChange={(nextType) => {
                onChange({ routeModelType: nextType });
              }}
            />
            <p className="text-[11px] text-muted-foreground">
              {t("catalogExtras.routeConfig.scopeHint")}
            </p>
          </section>

          <RouteConfigEditor
            modelType={form.routeModelType}
            value={form.routeConfig}
            hasRouteScript={derivedHooks.includes("onRoute")}
            onChange={(nextCfg) => {
              onChange({ routeConfig: nextCfg });
            }}
            onExportScript={onExportRouteScript}
          />
        </>
      )}

      {/* Route Order Info Card */}
      {resource === "routes" && mode === "edit" && position !== null && (
        <section className="flex items-center justify-between gap-3 rounded-xl border border-border/80 bg-card/40 px-4 py-3">
          <div className="flex items-center gap-2 text-xs text-muted-foreground">
            <RouteIcon className="size-4" />
            <span>{t("catalogExtras.properties.routeOrderHint")}</span>
          </div>
          <Badge variant="outline" className="mono">
            #{position + 1}
          </Badge>
        </section>
      )}

      {/* Child Models Overview (edit mode for providers / projects) */}
      {mode === "edit" && (resource === "providers" || resource === "projects") && (
        <section className="rounded-xl border border-border/80 bg-card/40 p-4">
          <div className="mb-2.5 flex flex-wrap items-center justify-between gap-2">
            <div className="flex items-center gap-2">
              <Boxes className="size-4 text-muted-foreground" />
              <span className="text-xs font-medium text-muted-foreground">
                {resource === "providers" ? t("catalogExtras.properties.associatedModels") : t("catalogExtras.properties.callModels")}
              </span>
              <Badge variant="secondary" className="mono text-[11px]">
                {childItems.length}
              </Badge>
            </div>
            {childModelTypesPresent.length > 1 ? (
              <div className="flex flex-wrap items-center gap-1">
                <button
                  type="button"
                  onClick={() => {
                    setChildTypeFilter("");
                  }}
                  className={cn(
                    "rounded-md border px-2 py-0.5 text-[10px] font-medium transition-colors",
                    childTypeFilter === ""
                      ? "border-primary/40 bg-primary/10 text-primary"
                      : "border-border/70 bg-background/60 text-muted-foreground hover:text-foreground",
                  )}
                >
                  {t("catalogExtras.modelTypes.all")} ({childItems.length})
                </button>
                {childModelTypesPresent.map(({ type, count }) => (
                  <button
                    key={type}
                    type="button"
                    onClick={() => {
                      setChildTypeFilter((cur) => (cur === type ? "" : type));
                    }}
                    className={cn(
                      "rounded-md border px-2 py-0.5 text-[10px] font-medium transition-colors",
                      childTypeFilter === type
                        ? MODEL_TYPE_META[type].activeTabClass
                        : "border-border/70 bg-background/60 text-muted-foreground hover:text-foreground",
                    )}
                  >
                    {t(`catalogExtras.modelTypes.short.${type}` as never)} ({count})
                  </button>
                ))}
              </div>
            ) : null}
          </div>
          {filteredChildItems.length === 0 ? (
            <p className="text-xs text-muted-foreground">{t("catalogExtras.properties.noChildModels")}</p>
          ) : (
            <div className="grid grid-cols-1 gap-2 sm:grid-cols-2 lg:grid-cols-3">
              {filteredChildItems.slice(0, 18).map((child) => {
                const displayName = child.name || child.slug || child.id;
                const childIcon =
                  child.icon?.trim() ||
                  inferPreviewIcon(
                    resource === "providers" ? "provider-models" : "project-models",
                    child.slug,
                    child.name,
                    effectiveIcon,
                  );
                const targetTo = catalogPath(
                  resource === "providers" ? "provider-models" : "project-models",
                  { edit: child.id },
                );
                return (
                  <Link
                    key={child.id || child.slug}
                    to={targetTo}
                    state="catalog-row"
                    title={`${displayName} (${child.slug || child.id})`}
                    className="flex min-w-0 items-center gap-2.5 rounded-lg border border-border/70 bg-background/70 px-3 py-2 text-start transition-colors hover:border-primary/40 hover:bg-muted/60"
                  >
                    <LobeIcon
                      key={`${child.id}:${childIcon}`}
                      slug={childIcon}
                      label={displayName}
                      size={24}
                    />
                    <div className="min-w-0 flex-1">
                      <div className="flex items-center gap-1.5">
                        <span className="truncate text-sm font-medium text-foreground">
                          {displayName}
                        </span>
                        {child.modelType ? (
                          <ModelTypeBadge type={child.modelType} compact className="shrink-0" />
                        ) : null}
                      </div>
                      <div className="mono truncate text-xs text-muted-foreground">
                        {child.slug || child.id}
                      </div>
                    </div>
                  </Link>
                );
              })}
              {filteredChildItems.length > 18 ? (
                <Link
                  to={catalogPath(
                    resource === "providers" ? "provider-models" : "project-models",
                    resource === "providers"
                      ? { provider_id: form.id, ...(childTypeFilter ? { model_type: childTypeFilter } : {}) }
                      : { project_id: form.id, ...(childTypeFilter ? { model_type: childTypeFilter } : {}) },
                  )}
                  className="flex items-center justify-center rounded-lg border border-dashed border-border/70 px-3 py-2 text-xs text-muted-foreground transition-colors hover:border-primary/40 hover:text-foreground"
                >
                  {t("catalogExtras.properties.viewAllModels", { count: filteredChildItems.length })}
                </Link>
              ) : null}
            </div>
          )}
        </section>
      )}

      {/* Script Inspector Panels (pure-code onInspector UI) */}
      {scope && scripts && onUpdateScript ? (
        <EntityScriptsInspectorSection
          scope={scope}
          entityId={form.id || undefined}
          entityDraft={{
            id: form.id,
            slug: form.slug,
            name: form.name,
            icon: form.icon,
            enabled: form.enabled,
          }}
          scripts={scripts}
          mode={mode}
          onUpdateScript={onUpdateScript}
          onEditScript={onEditScript}
        />
      ) : null}

      {/* Derived Script Summary Card (edit mode only) */}
      {mode === "edit" ? (
        <section className="flex flex-wrap items-center justify-between gap-3 rounded-xl border border-border/80 bg-card/40 p-4">
          <div className="min-w-0 flex-1 space-y-1.5">
            <div className="flex items-center gap-2">
              <Code2 className="size-4 text-muted-foreground" />
              <span className="text-xs font-medium text-muted-foreground">{t("catalogExtras.properties.scriptChain")}</span>
              <Badge variant="secondary" className="mono text-[11px]">
                {scriptCount}
              </Badge>
            </div>
            {derivedHooks.length > 0 || derivedTags.length > 0 ? (
              <div className="flex flex-wrap items-center gap-1.5 pt-0.5">
                {derivedHooks.map((hook) => (
                  <Badge key={hook} variant="outline" className="mono text-[10px] font-normal">
                    {hook}
                  </Badge>
                ))}
                {derivedTags.map((tag) => (
                  <Badge key={tag} variant="secondary" className="mono text-[10px] font-normal">
                    {tag}
                  </Badge>
                ))}
              </div>
            ) : (
              <p className="text-xs text-muted-foreground">{t("catalogExtras.properties.noScripts")}</p>
            )}
          </div>
          <Button
            type="button"
            variant="outline"
            size="sm"
            className="gap-1.5"
            onClick={onOpenScripts}
          >
            <span>{t("catalogExtras.properties.editScripts")}</span>
            <ArrowRight className="size-3.5" />
          </Button>
        </section>
      ) : null}
      {mode === "edit" && resource === "providers" && (
        <section className="space-y-3 rounded-xl border border-border/80 bg-card/40 p-4">
          <div className="flex items-center justify-between">
            <Label htmlFor="provider-probe" className="text-xs text-muted-foreground"><HeartPulse className="size-4" />{t("catalogExtras.properties.healthCheck")}</Label>
            <Switch
              id="provider-probe"
              checked={form.healthCheckEnabled}
              disabled={!hasEnabledChatModel && !form.healthCheckEnabled}
              onCheckedChange={(healthCheckEnabled) => {
                const isSelectedChat = chatProbeModels.some((m) => m.id === form.healthCheckModelId);
                onChange({
                  healthCheckEnabled,
                  ...(!healthCheckEnabled && form.healthCheckModelId && !isSelectedChat
                    ? { healthCheckModelId: "" }
                    : {}),
                });
              }}
            />
          </div>
          <ParentSearchCombobox
            label={t("catalogExtras.properties.healthModel")}
            placeholder={t("catalogExtras.properties.healthModelPlaceholder")}
            options={chatProbeModels.filter((c) => c.enabled !== false || c.id === form.healthCheckModelId)}
            value={form.healthCheckModelId}
            error={errors.healthCheckModelId}
            disabled={!hasEnabledChatModel && !form.healthCheckModelId}
            onSelect={healthCheckModelId => { onChange({ healthCheckModelId }); }}
          />
          <p className="text-xs text-muted-foreground">{t("catalogExtras.properties.healthDesc")}</p>
          {!hasEnabledChatModel ? (
            <p className="rounded-lg border border-amber-500/30 bg-amber-500/10 px-2.5 py-1.5 text-xs text-amber-700 dark:text-amber-300">
              {t("catalogExtras.properties.healthRequiresChatModel")}
            </p>
          ) : null}
        </section>
      )}
    </div>
  );
}
