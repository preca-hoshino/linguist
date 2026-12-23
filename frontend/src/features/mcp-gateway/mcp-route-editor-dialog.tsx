import { useCallback, useEffect, useMemo, useState } from "react";
import { useTranslation } from "react-i18next";
import {
  ArrowRight,
  Code2,
  GitBranch,
  GitCompareArrows,
  Route as RouteIcon,
  X,
} from "lucide-react";
import { toast } from "sonner";
import { useAuth } from "@/context/auth-provider";
import { cn } from "@/lib/utils";
import { prefetchCatalogIcons, validateScripts } from "@/features/catalog/api";
import {
  createClientKey,
  toScriptDrafts,
  uniqueScriptSlug,
} from "@/features/catalog/script-io";
import type {
  McpCompiledBinding,
  ScriptDraftItem,
  ScriptItem,
  ScriptSummaryItem,
  ValidateScriptsResult,
} from "@/features/catalog/types";
import { EntityScriptsInspectorSection } from "@/features/script-inspector";
import { ConfirmDialog } from "@/components/confirm-dialog";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { Skeleton } from "@/components/ui/skeleton";
import { Switch } from "@/components/ui/switch";
import {
  createMcpScriptTemplate,
  McpScriptsPane,
  readMcpUploadedScripts,
  type McpHookTemplateId,
} from "./mcp-scripts-pane";
import { IdentityCapsule, type McpEditorTab } from "./mcp-editor-dialog";

export interface McpRouteListItem {
  id: string;
  slug: string;
  name: string;
  icon: string;
  enabled: boolean;
  position: number | null;
  derivedTags?: string[];
  derivedHooks?: string[];
  derivedBindings?: McpCompiledBinding[];
  bindingCount: number;
  scriptCount: number;
  scriptsSummary?: ScriptSummaryItem[];
}

function toPayloadScripts(drafts: ScriptDraftItem[]): ScriptItem[] {
  return drafts.map(({ id, slug, name, enabled, code, config, configVersion, secretValues }) => ({
    id,
    slug,
    name,
    enabled,
    code,
    config: config ?? {},
    configVersion: configVersion ?? 1,
    ...(secretValues && Object.keys(secretValues).length > 0 ? { secretValues } : {}),
  }));
}

export function McpRouteEditorDialog({
  mode,
  routeId,
  initialTab = "properties",
  initialScriptId,
  onSaved,
  onClose,
}: {
  mode: "create" | "edit";
  routeId?: string;
  initialTab?: McpEditorTab;
  initialScriptId?: string;
  onSaved: () => void;
  onClose: () => void;
}) {
  const { t } = useTranslation();
  const { csrfToken } = useAuth();
  const [loading, setLoading] = useState(mode === "edit");
  const [saving, setSaving] = useState(false);
  const [validating, setValidating] = useState(false);
  const [activeTab, setActiveTab] = useState<McpEditorTab>(
    mode === "create" ? "properties" : initialTab,
  );
  const [activeScriptIdx, setActiveScriptIdx] = useState(0);
  const [validation, setValidation] = useState<ValidateScriptsResult | null>(null);
  const [errorMsg, setErrorMsg] = useState("");
  const [deleteConfirmOpen, setDeleteConfirmOpen] = useState(false);
  const [discardConfirmOpen, setDiscardConfirmOpen] = useState(false);

  const [name, setName] = useState("");
  const [slug, setSlug] = useState("");
  const [icon, setIcon] = useState("mcp");
  const [enabled, setEnabled] = useState(true);
  const [position, setPosition] = useState<number | null>(null);
  const [derivedHooks, setDerivedHooks] = useState<string[]>([]);
  const [derivedTags, setDerivedTags] = useState<string[]>([]);
  const [derivedBindings, setDerivedBindings] = useState<McpCompiledBinding[]>([]);
  const [scripts, setScripts] = useState<ScriptDraftItem[]>([]);
  const [initialSnapshot, setInitialSnapshot] = useState("");

  useEffect(() => {
    prefetchCatalogIcons();
  }, []);

  const currentSnapshot = useMemo(
    () =>
      JSON.stringify({
        name,
        slug,
        icon,
        enabled,
        scripts: toPayloadScripts(scripts),
      }),
    [name, slug, icon, enabled, scripts],
  );

  useEffect(() => {
    if (mode === "create") {
      setInitialSnapshot(currentSnapshot);
      return;
    }
    if (!routeId) return;
    const c = new AbortController();
    setLoading(true);
    fetch(`/api/v1/mcp/routes/detail?id=${encodeURIComponent(routeId)}`, {
      credentials: "same-origin",
      signal: c.signal,
    })
      .then((r) => (r.ok ? r.json() : null))
      .then(
        (
          d: {
            item: {
              id: string;
              slug: string;
              name: string;
              icon: string;
              enabled: boolean;
              position: number | null;
              derivedHooks: string[];
              derivedTags: string[];
              derivedBindings: McpCompiledBinding[];
              scripts: ScriptItem[];
            };
          } | null,
        ) => {
          if (!d?.item) return;
          const it = d.item;
          const drafted = toScriptDrafts(it.scripts);
          setName(it.name);
          setSlug(it.slug);
          setIcon(it.icon || "mcp");
          setEnabled(it.enabled);
          setPosition(it.position ?? null);
          setDerivedHooks(it.derivedHooks);
          setDerivedTags(it.derivedTags);
          setDerivedBindings(it.derivedBindings);
          setScripts(drafted);
          if (initialScriptId) {
            const idx = drafted.findIndex((s) => s.id === initialScriptId);
            if (idx >= 0) setActiveScriptIdx(idx);
          }
          setInitialSnapshot(
            JSON.stringify({
              name: it.name,
              slug: it.slug,
              icon: it.icon || "mcp",
              enabled: it.enabled,
              scripts: toPayloadScripts(drafted),
            }),
          );
        },
      )
      .catch(() => {})
      .finally(() => {
        if (!c.signal.aborted) setLoading(false);
      });
    return () => {
      c.abort();
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [mode, routeId]);

  const isDirty = Boolean(initialSnapshot) && currentSnapshot !== initialSnapshot;

  const requestClose = useCallback(() => {
    if (isDirty) setDiscardConfirmOpen(true);
    else onClose();
  }, [isDirty, onClose]);

  const handleSave = async () => {
    if (!name.trim() || !slug.trim()) {
      setErrorMsg(t("mcpGateway.common.errNameSlugRequired"));
      return;
    }
    setSaving(true);
    setErrorMsg("");
    try {
      const res = await fetch("/api/v1/mcp/routes", {
        method: mode === "edit" ? "PUT" : "POST",
        credentials: "same-origin",
        headers: {
          "content-type": "application/json",
          "x-csrf-token": csrfToken,
        },
        body: JSON.stringify({
          ...(mode === "edit" && routeId ? { id: routeId } : {}),
          slug: slug.trim(),
          name: name.trim(),
          icon: icon.trim() || "mcp",
          enabled,
          scripts: toPayloadScripts(scripts),
        }),
      });
      if (!res.ok) {
        const text = await res.text();
        setErrorMsg(text || t("mcpGateway.routes.toastSaveErr"));
        return;
      }
      toast.success(
        mode === "edit"
          ? t("mcpGateway.routes.toastUpdated")
          : t("mcpGateway.routes.toastCreated"),
      );
      onSaved();
      onClose();
    } finally {
      setSaving(false);
    }
  };

  const handleDelete = async () => {
    if (!routeId) return;
    setSaving(true);
    try {
      const res = await fetch(`/api/v1/mcp/routes?id=${encodeURIComponent(routeId)}`, {
        method: "DELETE",
        credentials: "same-origin",
        headers: { "x-csrf-token": csrfToken },
      });
      if (!res.ok) {
        toast.error(t("mcpGateway.routes.toastDeleteErr"));
        return;
      }
      toast.success(t("mcpGateway.routes.toastDeleted", { name: name || slug }));
      onSaved();
      onClose();
    } finally {
      setSaving(false);
      setDeleteConfirmOpen(false);
    }
  };

  const handleValidate = async () => {
    setValidating(true);
    try {
      const res = await validateScripts(toPayloadScripts(scripts), "mcpRoute", csrfToken);
      setValidation(res);
      if (res.ok) {
        if (Array.isArray(res.tags)) setDerivedTags(res.tags);
        if (Array.isArray(res.hooks)) setDerivedHooks(res.hooks);
        if (Array.isArray(res.bindings)) setDerivedBindings(res.bindings);
      }
    } catch (err) {
      setValidation({
        ok: false,
        message: err instanceof Error ? err.message : t("mcpGateway.common.validateFailed"),
      });
    } finally {
      setValidating(false);
    }
  };

  const addScript = (template: McpHookTemplateId = "default") => {
    const used = new Set(scripts.map((s) => s.slug));
    const slugVal = uniqueScriptSlug("mcp-route.ts", used);
    setScripts((prev) => [
      ...prev,
      {
        id: "",
        slug: slugVal,
        name: template === "default" ? t("mcpGateway.routes.defaultHookName") : template,
        enabled: true,
        code: createMcpScriptTemplate("mcpRoute", template),
        clientKey: createClientKey(),
      },
    ]);
    setActiveScriptIdx(scripts.length);
  };

  const hasScriptIssue = validation !== null && !validation.ok;

  return (
    <>
      <Dialog
        open
        onOpenChange={(nextOpen) => {
          if (!nextOpen) requestClose();
        }}
      >
        <DialogContent
          showCloseButton={false}
          className={cn(
            "flex w-[94vw] max-w-[94vw] flex-col gap-0 overflow-hidden rounded-2xl border-border/80 bg-background/98 p-0 shadow-2xl",
            mode === "create"
              ? "max-h-[86vh] sm:max-w-3xl"
              : "h-[86vh] max-h-[820px] sm:max-w-[92vw] lg:max-w-5xl",
          )}
          onEscapeKeyDown={(e) => {
            if (
              document.activeElement?.closest(".monaco-editor") ||
              document.querySelector('[data-icon-picker-modal="true"]')
            ) {
              e.preventDefault();
            }
          }}
          onPointerDownOutside={(e) => {
            const target = e.target as HTMLElement | null;
            if (
              target?.closest(".monaco-editor") ||
              target?.closest('[data-icon-picker-modal="true"]') ||
              document.querySelector('[data-icon-picker-modal="true"]')
            ) {
              e.preventDefault();
            }
          }}
          onInteractOutside={(e) => {
            const target = e.target as HTMLElement | null;
            if (
              target?.closest(".monaco-editor") ||
              target?.closest('[data-icon-picker-modal="true"]') ||
              document.querySelector('[data-icon-picker-modal="true"]')
            ) {
              e.preventDefault();
            }
          }}
          onKeyDown={(e) => {
            if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "s") {
              e.preventDefault();
              if (!saving && !loading) void handleSave();
            }
          }}
        >
          <DialogHeader className="flex-row flex-wrap items-center justify-between gap-3 border-b border-border/75 px-5 py-4 text-start">
            <div className="flex min-w-0 flex-1 items-center gap-3">
              <div className="flex size-10 shrink-0 items-center justify-center rounded-xl border border-border/80 bg-muted/30">
                <GitBranch className="size-5 text-primary" />
              </div>
              <div className="min-w-0 flex-1 space-y-0.5">
                <DialogTitle className="truncate text-base font-semibold tracking-tight">
                  {mode === "create"
                    ? t("mcpGateway.routes.createTitle")
                    : t("mcpGateway.routes.editTitle")}
                </DialogTitle>
                <p className="truncate text-xs text-muted-foreground">
                  {t("mcpGateway.routes.editorSubtitle")}
                </p>
              </div>
              <DialogDescription className="sr-only">
                {t("mcpGateway.routes.editorSrDesc")}
              </DialogDescription>
            </div>

            <div className="flex shrink-0 items-center gap-2.5">
              {mode === "edit" && isDirty ? (
                <span className="inline-flex items-center gap-1.5 rounded-md border border-amber-500/30 bg-amber-500/10 px-2 py-1 text-xs font-medium text-amber-600 dark:text-amber-400">
                  <span className="size-1.5 rounded-full bg-amber-500" />
                  {t("mcpGateway.common.unsaved")}
                </span>
              ) : null}

              {mode === "edit" ? (
                <>
                  <div
                    role="tablist"
                    aria-label={t("mcpGateway.common.modeSwitchAria")}
                    className="inline-flex h-9 items-center rounded-lg border border-border/80 bg-muted/40 p-0.5"
                  >
                    <button
                      type="button"
                      role="tab"
                      aria-selected={activeTab === "properties"}
                      onClick={() => {
                        setActiveTab("properties");
                      }}
                      className={cn(
                        "inline-flex h-7.5 items-center rounded-md px-3 text-xs font-medium transition-all",
                        activeTab === "properties"
                          ? "bg-background text-foreground shadow-xs"
                          : "text-muted-foreground hover:text-foreground",
                      )}
                    >
                      {t("mcpGateway.common.properties")}
                    </button>
                    <button
                      type="button"
                      role="tab"
                      aria-selected={activeTab === "scripts"}
                      onClick={() => {
                        setActiveTab("scripts");
                      }}
                      className={cn(
                        "inline-flex h-7.5 items-center gap-1.5 rounded-md px-3 text-xs font-medium transition-all",
                        activeTab === "scripts"
                          ? "bg-background text-foreground shadow-xs"
                          : "text-muted-foreground hover:text-foreground",
                      )}
                    >
                      <span>{t("mcpGateway.common.scripts")}</span>
                      <Badge
                        variant={activeTab === "scripts" ? "secondary" : "outline"}
                        className="mono h-4 px-1.5 text-[10px] font-normal"
                      >
                        {scripts.length}
                      </Badge>
                      {hasScriptIssue ? (
                        <span className="size-1.5 rounded-full bg-destructive" />
                      ) : null}
                    </button>
                  </div>

                  <label className="flex h-9 cursor-pointer items-center gap-2 rounded-lg border border-border/80 bg-muted/25 px-3 text-xs select-none">
                    <span
                      className={cn(
                        "size-1.5 rounded-full",
                        enabled ? "bg-emerald-500" : "bg-muted-foreground/50",
                      )}
                    />
                    <span className="hidden font-medium text-foreground/90 sm:inline">
                      {enabled ? t("common.enabled") : t("common.disabled")}
                    </span>
                    <Switch size="sm" checked={enabled} onCheckedChange={setEnabled} />
                  </label>
                </>
              ) : null}

              <button
                type="button"
                aria-label={t("mcpGateway.common.closeAria")}
                onClick={requestClose}
                className="flex size-9 items-center justify-center rounded-lg border border-border/80 bg-muted/20 text-muted-foreground transition-colors hover:bg-muted/60 hover:text-foreground focus-visible:ring-2 focus-visible:ring-ring focus-visible:outline-none"
              >
                <X className="size-4" />
              </button>
            </div>
          </DialogHeader>

          {loading ? (
            <div className="flex-1 space-y-4 p-6">
              <Skeleton className="mx-auto h-20 max-w-3xl rounded-xl" />
              <Skeleton className="mx-auto h-44 max-w-3xl rounded-xl" />
            </div>
          ) : mode === "create" || activeTab === "properties" ? (
            <div className="min-h-0 flex-1 overflow-y-auto px-5 py-5">
              <div className="mx-auto w-full max-w-3xl space-y-4">
                <IdentityCapsule
                  icon={icon}
                  name={name}
                  slug={slug}
                  namePlaceholder={t("mcpGateway.routes.namePlaceholder")}
                  slugPlaceholder={t("mcpGateway.routes.slugPlaceholder")}
                  onChangeIcon={setIcon}
                  onChangeName={setName}
                  onChangeSlug={setSlug}
                />

                {mode === "edit" && position !== null ? (
                  <section className="flex items-center justify-between gap-3 rounded-xl border border-border/80 bg-card/40 px-4 py-3">
                    <div className="flex items-center gap-2 text-xs text-muted-foreground">
                      <RouteIcon className="size-4" />
                      <span>{t("catalogExtras.properties.routeOrderHint")}</span>
                    </div>
                    <Badge variant="outline" className="mono">
                      #{position + 1}
                    </Badge>
                  </section>
                ) : null}

                {mode === "edit" ? (
                  <section className="space-y-3 rounded-xl border border-border/80 bg-card/40 p-4">
                    <div className="flex items-center justify-between gap-2">
                      <div className="flex items-center gap-2">
                        <GitCompareArrows className="size-4 text-muted-foreground" />
                        <span className="text-xs font-medium text-muted-foreground">
                          {t("mcpGateway.routes.derivedBindingsTitle")}
                        </span>
                      </div>
                      <Badge variant="secondary" className="mono text-[11px]">
                        {derivedBindings.length}
                      </Badge>
                    </div>

                    {derivedBindings.length === 0 ? (
                      <p className="text-xs text-muted-foreground">
                        {t("mcpGateway.routes.noDerivedBindings")}
                      </p>
                    ) : (
                      <div className="space-y-2">
                        {derivedBindings.map((b, idx) => (
                          <div
                            key={`${b.server}-${idx}`}
                            className="flex flex-wrap items-center justify-between gap-2 rounded-lg border border-border/70 bg-background/70 px-3 py-2 text-xs"
                          >
                            <div className="flex flex-wrap items-center gap-1.5">
                              <span className="mono font-medium text-foreground">
                                {b.endpoints.join(", ")}
                              </span>
                              <ArrowRight className="size-3 text-muted-foreground" />
                              <span className="mono font-medium text-primary">{b.server}</span>
                              {b.fallbacks.length > 0 ? (
                                <Badge variant="outline" className="mono text-[10px] font-normal">
                                  fallback: {b.fallbacks.join(", ")}
                                </Badge>
                              ) : null}
                            </div>
                            <div className="flex flex-wrap items-center gap-1.5">
                              {b.namespacePrefix ? (
                                <Badge variant="secondary" className="mono text-[10px] font-normal">
                                  {b.namespacePrefix}*
                                </Badge>
                              ) : null}
                              {b.readOnlyOnly ? (
                                <Badge variant="outline" className="text-[10px] font-normal">
                                  {t("mcpGateway.endpoints.readOnlyLabel")}
                                </Badge>
                              ) : null}
                            </div>
                          </div>
                        ))}
                      </div>
                    )}
                  </section>
                ) : null}

                {mode === "edit" ? (
                  <section className="flex flex-wrap items-center justify-between gap-3 rounded-xl border border-border/80 bg-card/40 p-4">
                    <div className="min-w-0 flex-1 space-y-1.5">
                      <div className="flex items-center gap-2">
                        <Code2 className="size-4 text-muted-foreground" />
                        <span className="text-xs font-medium text-muted-foreground">
                          {t("mcpGateway.common.scriptChain")}
                        </span>
                        <Badge variant="secondary" className="mono text-[11px]">
                          {scripts.length}
                        </Badge>
                      </div>
                      {derivedHooks.length > 0 || derivedTags.length > 0 ? (
                        <div className="flex flex-wrap items-center gap-1.5 pt-0.5">
                          {derivedHooks.map((h) => (
                            <Badge key={h} variant="outline" className="mono text-[10px] font-normal">
                              {h}
                            </Badge>
                          ))}
                          {derivedTags.map((tag) => (
                            <Badge key={tag} variant="secondary" className="mono text-[10px] font-normal">
                              {tag}
                            </Badge>
                          ))}
                        </div>
                      ) : (
                        <p className="text-xs text-muted-foreground">
                          {t("mcpGateway.routes.scriptHint")}
                        </p>
                      )}
                    </div>
                    <Button
                      type="button"
                      variant="outline"
                      size="sm"
                      className="gap-1.5"
                      onClick={() => {
                        setActiveTab("scripts");
                      }}
                    >
                      <span>{t("mcpGateway.common.editScripts")}</span>
                      <ArrowRight className="size-3.5" />
                    </Button>
                  </section>
                ) : null}

                <EntityScriptsInspectorSection
                  scope="mcpRoute"
                  entityId={routeId}
                  entityDraft={{ id: routeId, slug, name, icon, enabled }}
                  scripts={scripts}
                  mode={mode}
                  onUpdateScript={(idx, patch) => {
                    setScripts((prev) => prev.map((s, i) => (i === idx ? { ...s, ...patch } : s)));
                  }}
                  onEditScript={(idx) => {
                    setActiveScriptIdx(idx);
                    setActiveTab("scripts");
                  }}
                />
              </div>
            </div>
          ) : (
            <McpScriptsPane
              kind="mcpRoute"
              entityId={routeId}
              entityDraft={{ id: routeId, slug, name, icon, enabled }}
              scripts={scripts}
              activeIdx={activeScriptIdx}
              validation={validation}
              validating={validating}
              onSelectScript={setActiveScriptIdx}
              onAddScript={addScript}
              onUpdateScript={(idx, patch) => {
                setScripts((prev) => prev.map((s, i) => (i === idx ? { ...s, ...patch } : s)));
              }}
              onRemoveScript={(idx) => {
                setScripts((prev) => prev.filter((_, i) => i !== idx));
                setActiveScriptIdx((curr) => Math.max(0, curr - (curr >= idx ? 1 : 0)));
              }}
              onReorderScripts={(fromIdx, toIdx) => {
                setScripts((prev) => {
                  const next = [...prev];
                  const [moved] = next.splice(fromIdx, 1);
                  if (!moved) return prev;
                  next.splice(toIdx, 0, moved);
                  return next;
                });
                setActiveScriptIdx(toIdx);
              }}
              onUploadFiles={(files) => {
                void readMcpUploadedScripts(files, new Set(scripts.map((s) => s.slug))).then(
                  (added) => {
                    if (added.length > 0) {
                      setScripts((prev) => [...prev, ...added]);
                      setActiveScriptIdx(scripts.length);
                    }
                  },
                );
              }}
              onValidate={() => void handleValidate()}
              onSaveShortcut={() => {
                if (!saving) void handleSave();
              }}
              onDismissValidation={() => {
                setValidation(null);
              }}
            />
          )}

          {errorMsg ? (
            <div className="border-t border-border/75 bg-destructive/5 px-5 py-2 text-xs text-destructive">
              {errorMsg}
            </div>
          ) : null}

          <DialogFooter className="flex-row items-center justify-between border-t border-border/75 px-5 py-3 sm:justify-between">
            <div>
              {mode === "edit" ? (
                <Button
                  type="button"
                  variant="ghost"
                  size="sm"
                  className="text-destructive hover:bg-destructive/10 hover:text-destructive"
                  disabled={saving || loading}
                  onClick={() => {
                    setDeleteConfirmOpen(true);
                  }}
                >
                  {t("mcpGateway.common.delete")}
                </Button>
              ) : null}
            </div>
            <div className="flex items-center gap-2">
              <Button type="button" variant="outline" size="sm" onClick={requestClose}>
                {t("mcpGateway.common.cancel")}
              </Button>
              <Button
                type="button"
                size="sm"
                disabled={saving || loading}
                onClick={() => void handleSave()}
              >
                {saving
                  ? mode === "create"
                    ? t("mcpGateway.common.creating")
                    : t("mcpGateway.common.saving")
                  : mode === "create"
                    ? t("mcpGateway.common.create")
                    : t("mcpGateway.common.saveConfig")}
              </Button>
            </div>
          </DialogFooter>
        </DialogContent>
      </Dialog>

      <ConfirmDialog
        open={deleteConfirmOpen}
        onOpenChange={setDeleteConfirmOpen}
        title={t("mcpGateway.routes.deleteTitle")}
        desc={t("mcpGateway.routes.deleteDesc", { name: name || slug, slug })}
        confirmText={t("mcpGateway.routes.deleteConfirm")}
        destructive
        isLoading={saving}
        handleConfirm={() => void handleDelete()}
      />

      <ConfirmDialog
        open={discardConfirmOpen}
        onOpenChange={setDiscardConfirmOpen}
        title={t("mcpGateway.common.discardTitle")}
        desc={t("mcpGateway.common.discardDesc")}
        confirmText={t("mcpGateway.common.discardConfirm")}
        destructive
        handleConfirm={() => {
          setDiscardConfirmOpen(false);
          onClose();
        }}
      />
    </>
  );
}
