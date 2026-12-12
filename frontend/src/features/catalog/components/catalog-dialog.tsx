import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import {
  Boxes,
  Cpu,
  FolderKanban,
  GitBranch,
  Server,
  X,
} from "lucide-react";
import { toast } from "sonner";
import { useAuth } from "@/context/auth-provider";
import { useRealtime } from "@/context/realtime-provider";
import { cn } from "@/lib/utils";
import { ConfirmDialog } from "@/components/confirm-dialog";
import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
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
  CatalogError,
  catalogErrorMessage,
  createCatalogItem,
  deleteCatalogItem,
  getCatalogDetails,
  listCatalog,
  prefetchCatalogIcons,
  updateCatalogItem,
  validateScripts,
} from "../api";
import { generateProjectKey } from "../project-key";
import {
  createClientKey,
  createScriptTemplate,
  parseUploadedScriptFiles,
  toScriptDrafts,
  uniqueScriptSlug,
  type ParsedUploadedScript,
  type ScriptHookTemplateId,
} from "../script-io";
import {
  catalogTitles,
  useCatalogRequest,
  type CatalogDialogTab,
  type CatalogResource,
  type DetailItems,
  type NamedItem,
  type ParentItem,
  type ScriptDraftItem,
  type ScriptItem,
  type ScriptScope,
  type ValidateScriptsResult,
} from "../types";
import {
  CatalogPropertiesPane,
  type CatalogFormState,
  type PropertyFieldErrors,
} from "./catalog-properties-pane";
import { CatalogScriptsPane } from "./catalog-scripts-pane";

const scriptScopeByResource: Record<CatalogResource, ScriptScope> = {
  providers: "provider",
  "provider-models": "model",
  projects: "project",
  "project-models": "callModel",
  routes: "route",
};

const resourceSubtitleMap: Record<CatalogResource, string> = {
  providers: "上游供应商凭据与脚本",
  "provider-models": "上游模型配置与脚本",
  projects: "项目网关路径、密钥与脚本",
  "project-models": "项目调用模型与脚本",
  routes: "路由匹配与调度脚本",
};

function ResourceHeaderIcon({ resource }: { resource: CatalogResource }) {
  const Icon =
    resource === "providers"
      ? Server
      : resource === "provider-models"
        ? Cpu
        : resource === "projects"
          ? FolderKanban
          : resource === "project-models"
            ? Boxes
            : GitBranch;
  return <Icon className="size-5 shrink-0 text-primary" />;
}

interface FullFormState extends CatalogFormState {
  scripts: ScriptDraftItem[];
  childItems: NamedItem[];
  parentSummary: { slug: string; name: string; icon: string } | null;
  position: number | null;
  derivedHooks: string[];
  derivedTags: string[];
}

function defaultForm(
  resource: CatalogResource,
  defaultParentId?: string,
  rev?: number,
): FullFormState {
  return {
    id: "",
    slug: "",
    name: "",
    icon: "",
    enabled: true,
    parentId: defaultParentId ?? "",
    apiKey: resource === "projects" ? generateProjectKey() : "",
    clearApiKey: false,
    hasApiKey: false,
    healthCheckEnabled: false,
    healthCheckModelId: "",
    scripts: [],
    childItems: [],
    parentSummary: null,
    position: null,
    derivedHooks: [],
    derivedTags: [],
    expectedRevision: rev,
  };
}

function detailToForm<K extends CatalogResource>(
  resource: K,
  item: DetailItems[K],
  revision: number,
): FullFormState {
  const parentId =
    resource === "provider-models" && "providerId" in item
      ? item.providerId
      : resource === "project-models" && "projectId" in item
        ? item.projectId
        : "";
  const parentSummary =
    resource === "provider-models" && "providerSlug" in item
      ? { slug: item.providerSlug, name: item.providerName, icon: item.providerIcon }
      : resource === "project-models" && "projectSlug" in item
        ? { slug: item.projectSlug, name: item.projectName, icon: item.projectIcon }
        : null;
  const childItems =
    resource === "providers" && "models" in item
      ? item.models
      : resource === "projects" && "callModels" in item
        ? item.callModels
        : [];
  const apiKey =
    (resource === "projects" || resource === "providers") && "apiKey" in item
      ? (item.apiKey ?? "")
      : "";
  const hasApiKey = resource === "providers" && "hasApiKey" in item ? item.hasApiKey : false;
  const previousApiKeyExpiresAt =
    resource === "projects" && "previousApiKeyExpiresAt" in item
      ? (item.previousApiKeyExpiresAt ?? null)
      : null;

  return {
    id: item.id,
    slug: item.slug,
    name: item.name,
    icon: item.icon,
    enabled: item.enabled,
    parentId,
    apiKey,
    clearApiKey: false,
    hasApiKey,
    healthCheckEnabled: "healthCheckEnabled" in item && item.healthCheckEnabled,
    healthCheckModelId: "healthCheckModelId" in item ? item.healthCheckModelId ?? "" : "",
    previousApiKeyExpiresAt,
    scripts: toScriptDrafts(item.scripts),
    childItems,
    parentSummary,
    position: item.position,
    derivedHooks: item.derivedHooks,
    derivedTags: item.derivedTags,
    expectedRevision: revision,
  };
}

function toEditableSnapshot(form: FullFormState) {
  return JSON.stringify({
    id: form.id,
    slug: form.slug,
    name: form.name,
    icon: form.icon,
    enabled: form.enabled,
    parentId: form.parentId,
    apiKey: form.apiKey,
    clearApiKey: form.clearApiKey,
    healthCheckEnabled: form.healthCheckEnabled,
    healthCheckModelId: form.healthCheckModelId,
    scripts: form.scripts.map((s) => ({
      id: s.id,
      slug: s.slug,
      name: s.name,
      enabled: s.enabled,
      code: s.code,
    })),
  });
}

function toPayloadScripts(scripts: readonly ScriptDraftItem[]): ScriptItem[] {
  return scripts.map((s) => ({
    id: s.id,
    slug: s.slug,
    name: s.name,
    enabled: s.enabled,
    code: s.code,
  }));
}

interface CatalogDialogProps<K extends CatalogResource> {
  resource: K;
  mode: "create" | "edit";
  query: string;
  defaultParentId?: string;
  initialTab?: CatalogDialogTab;
  initialScriptId?: string;
  currentRevision: number;
  onSaved: () => void;
  onClose: () => void;
}

export function CatalogDialog<K extends CatalogResource>({
  resource,
  mode,
  query,
  defaultParentId,
  initialTab = "properties",
  initialScriptId,
  currentRevision,
  onSaved,
  onClose,
}: CatalogDialogProps<K>) {
  const { csrfToken, handleUnauthorized } = useAuth();
  const { onEvent } = useRealtime();

  const [attempt, setAttempt] = useState(0);
  const [remoteConflict, setRemoteConflict] = useState(false);
  const [initialForm, setInitialForm] = useState<FullFormState>(() =>
    defaultForm(resource, defaultParentId, currentRevision),
  );
  const [form, setForm] = useState<FullFormState>(() =>
    defaultForm(resource, defaultParentId, currentRevision),
  );
  const [activeTab, setActiveTab] = useState<CatalogDialogTab>(
    mode === "create" ? "properties" : initialTab,
  );
  const [activeScriptIdx, setActiveScriptIdx] = useState(0);
  const [validation, setValidation] = useState<ValidateScriptsResult | null>(null);
  const [validating, setValidating] = useState(false);
  const [saving, setSaving] = useState(false);
  const [errorMsg, setErrorMsg] = useState("");
  const [propertyErrors, setPropertyErrors] = useState<PropertyFieldErrors>({});
  const [scriptErrors, setScriptErrors] = useState<Record<number, { slug?: string }>>({});
  const [deleteConfirmOpen, setDeleteConfirmOpen] = useState(false);
  const [discardConfirmOpen, setDiscardConfirmOpen] = useState(false);
  const [parentChoices, setParentChoices] = useState<ParentItem[]>([]);
  const [pendingConflicts, setPendingConflicts] = useState<ParsedUploadedScript[]>([]);

  const nameInputRef = useRef<HTMLInputElement>(null);
  const slugInputRef = useRef<HTMLInputElement>(null);
  const apiKeyInputRef = useRef<HTMLInputElement>(null);

  useEffect(() => {
    prefetchCatalogIcons();
  }, []);

  useEffect(() => {
    if (resource !== "provider-models" && resource !== "project-models") return;
    const controller = new AbortController();
    const parentRes = resource === "provider-models" ? "providers" : "projects";
    void listCatalog(parentRes, "page_size=100", controller.signal)
      .then((res) => {
        if (!controller.signal.aborted) {
          setParentChoices(res.items);
        }
      })
      .catch(() => {});
    return () => {
      controller.abort();
    };
  }, [resource]);

  const request = useCallback(
    (signal: AbortSignal) => {
      if (mode === "create") {
        return Promise.resolve(null);
      }
      return getCatalogDetails(resource, query, signal);
    },
    [mode, query, resource],
  );
  const result = useCatalogRequest(request, attempt);

  useEffect(() => {
    if (result?.error instanceof CatalogError && result.error.status === 401) {
      handleUnauthorized();
    }
  }, [result?.error, handleUnauthorized]);

  useEffect(() => {
    if (mode === "edit" && result?.data) {
      const next = detailToForm(resource, result.data.item, result.data.revision);
      setInitialForm(next);
      setForm(next);
      const requestedIndex = initialScriptId ? next.scripts.findIndex((script) => script.id === initialScriptId) : 0;
      setActiveScriptIdx(Math.max(0, requestedIndex));
      if (initialScriptId && requestedIndex < 0) toast.error("该脚本已不存在或不属于此对象");
      setValidation(null);
      setPropertyErrors({});
      setScriptErrors({});
      setErrorMsg("");
    }
  }, [mode, resource, result?.data, initialScriptId]);

  const isDirty = useMemo(
    () => toEditableSnapshot(form) !== toEditableSnapshot(initialForm),
    [form, initialForm],
  );

  useEffect(() => {
    if (mode !== "edit") return undefined;
    return onEvent("catalog.changed", (data) => {
      const rev =
        typeof data === "object" && data !== null && "revision" in data
          ? (data as { revision?: unknown }).revision
          : undefined;
      if (typeof rev === "number" && result?.data && rev === result.data.revision) {
        return;
      }
      if (isDirty) {
        setRemoteConflict(true);
      } else {
        setRemoteConflict(false);
        setAttempt((a) => a + 1);
      }
    });
  }, [isDirty, mode, onEvent, result?.data]);

  const loadingEdit = mode === "edit" && !result;

  function requestClose() {
    if (isDirty) {
      setDiscardConfirmOpen(true);
    } else {
      onClose();
    }
  }

  function patchForm(patch: Partial<CatalogFormState>) {
    setForm((prev) => ({ ...prev, ...patch }));
    if ("healthCheckModelId" in patch || "healthCheckEnabled" in patch) setPropertyErrors(prev => ({ ...prev, healthCheckModelId: undefined }));
    if (patch.name !== undefined || patch.slug !== undefined || patch.parentId !== undefined || patch.apiKey !== undefined) {
      setPropertyErrors((prev) => ({
        ...prev,
        ...(patch.name !== undefined ? { name: undefined } : {}),
        ...(patch.slug !== undefined ? { slug: undefined } : {}),
        ...(patch.parentId !== undefined ? { parentId: undefined } : {}),
        ...(patch.apiKey !== undefined ? { apiKey: undefined } : {}),
      }));
    }
  }

  function addScript(template: ScriptHookTemplateId = "default") {
    const existingSlugs = new Set(form.scripts.map((s) => s.slug.trim().toLowerCase()));
    const idx = form.scripts.length + 1;
    const baseSlug = template !== "default" && template !== "blank" ? template.toLowerCase() : `script-${idx}`;
    const slug = uniqueScriptSlug(baseSlug, existingSlugs);
    const unit: ScriptDraftItem = {
      id: "",
      clientKey: createClientKey(),
      slug,
      name: `Script ${idx}`,
      enabled: true,
      code: createScriptTemplate(resource, template),
    };
    const nextIdx = form.scripts.length;
    setForm((prev) => ({ ...prev, scripts: [...prev.scripts, unit] }));
    setActiveScriptIdx(nextIdx);
    setActiveTab("scripts");
    setValidation(null);
  }

  function updateScript(idx: number, patch: Partial<ScriptDraftItem>) {
    setForm((prev) => ({
      ...prev,
      scripts: prev.scripts.map((item, i) => (i === idx ? { ...item, ...patch } : item)),
    }));
    if (patch.slug !== undefined) {
      setScriptErrors((prev) => {
        if (!prev[idx]) return prev;
        return Object.fromEntries(
          Object.entries(prev).filter(([k]) => Number(k) !== idx),
        );
      });
    }
  }

  function removeScript(idx: number) {
    const removed = form.scripts[idx];
    if (!removed) return;
    setForm((prev) => ({
      ...prev,
      scripts: prev.scripts.filter((_, i) => i !== idx),
    }));
    setActiveScriptIdx((prevIdx) => {
      const nextLen = form.scripts.length - 1;
      if (nextLen <= 0) return 0;
      if (idx < prevIdx) return prevIdx - 1;
      return Math.min(prevIdx, nextLen - 1);
    });
    setScriptErrors({});
    toast(`已删除脚本「${removed.name || removed.slug}」`, {
      duration: 5000,
      action: {
        label: "撤销",
        onClick: () => {
          setForm((prev) => {
            const next = [...prev.scripts];
            const insertAt = Math.min(idx, next.length);
            next.splice(insertAt, 0, removed);
            return { ...prev, scripts: next };
          });
          setActiveScriptIdx(idx);
        },
      },
    });
  }

  function reorderScripts(fromIdx: number, toIdx: number) {
    if (fromIdx === toIdx || fromIdx < 0 || toIdx < 0) return;
    setForm((prev) => {
      if (fromIdx >= prev.scripts.length || toIdx >= prev.scripts.length) return prev;
      const next = [...prev.scripts];
      const [moved] = next.splice(fromIdx, 1);
      if (!moved) return prev;
      next.splice(toIdx, 0, moved);
      return { ...prev, scripts: next };
    });
    setActiveScriptIdx((cur) => {
      if (cur === fromIdx) return toIdx;
      if (fromIdx < cur && toIdx >= cur) return cur - 1;
      if (fromIdx > cur && toIdx <= cur) return cur + 1;
      return cur;
    });
  }

  async function handleUploadFiles(files: FileList | File[]) {
    const fileArray = Array.from(files);
    if (fileArray.length === 0) return;
    const { imported, errors } = await parseUploadedScriptFiles(fileArray);
    for (const err of errors) {
      toast.error(err);
    }
    if (imported.length === 0) return;

    const existingSlugs = new Set(form.scripts.map((s) => s.slug.trim().toLowerCase()));
    const directAdds: ScriptDraftItem[] = [];
    const conflicts: ParsedUploadedScript[] = [];

    for (const item of imported) {
      if (existingSlugs.has(item.slug.toLowerCase())) {
        conflicts.push(item);
      } else {
        existingSlugs.add(item.slug.toLowerCase());
        directAdds.push({
          id: "",
          clientKey: createClientKey(),
          slug: item.slug,
          name: item.name,
          enabled: item.enabled,
          code: item.code,
        });
      }
    }

    if (directAdds.length > 0) {
      const firstNewIdx = form.scripts.length;
      setForm((prev) => ({ ...prev, scripts: [...prev.scripts, ...directAdds] }));
      setActiveScriptIdx(firstNewIdx);
      toast.success(`已导入 ${directAdds.length} 个脚本`);
    }

    if (conflicts.length > 0) {
      setPendingConflicts(conflicts);
    }
  }

  function resolveConflicts(strategy: "overwrite" | "rename") {
    if (pendingConflicts.length === 0) return;
    setForm((prev) => {
      const next = [...prev.scripts];
      const existingSlugs = new Set(next.map((s) => s.slug.trim().toLowerCase()));

      for (const item of pendingConflicts) {
        if (strategy === "overwrite") {
          const idx = next.findIndex(
            (s) => s.slug.trim().toLowerCase() === item.slug.toLowerCase(),
          );
          if (idx >= 0) {
            const target = next[idx];
            if (target) {
              next[idx] = {
                ...target,
                code: item.code,
                name: target.name || item.name,
              };
            }
            continue;
          }
        }
        const unique = uniqueScriptSlug(item.slug, existingSlugs);
        existingSlugs.add(unique);
        next.push({
          id: "",
          clientKey: createClientKey(),
          slug: unique,
          name: item.name,
          enabled: item.enabled,
          code: item.code,
        });
      }
      return { ...prev, scripts: next };
    });
    toast.success(
      strategy === "overwrite"
        ? `已覆盖 ${pendingConflicts.length} 个同名脚本代码`
        : `已另存 ${pendingConflicts.length} 个新脚本`,
    );
    setPendingConflicts([]);
  }

  async function handleValidate() {
    setErrorMsg("");
    setValidation(null);
    setValidating(true);
    try {
      const scriptScope = scriptScopeByResource[resource];
      const res = await validateScripts(toPayloadScripts(form.scripts), scriptScope, csrfToken);
      setValidation(res);
      if (res.ok) {
        toast.success("脚本链编译校验通过");
      } else {
        toast.error(res.message || "脚本校验未通过");
      }
    } catch (err) {
      if (err instanceof CatalogError && err.status === 401) {
        handleUnauthorized();
        return;
      }
      const msg = catalogErrorMessage(err);
      setValidation({ ok: false, message: msg });
      toast.error(msg);
    } finally {
      setValidating(false);
    }
  }

  const handleSave = useCallback(async () => {
    const nextPropErrors: PropertyFieldErrors = {};
    const trimmedSlug = form.slug.trim();
    const trimmedName = form.name.trim();

    if (!trimmedName) {
      nextPropErrors.name = "显示名称不能为空";
    }
    if (!trimmedSlug) {
      nextPropErrors.slug = "代号 (Slug) 不能为空";
    } else if (resource === "projects" && !/^[A-Za-z0-9_-]+$/.test(trimmedSlug)) {
      nextPropErrors.slug = "仅支持字母、数字、下划线或连字符";
    } else if (resource === "project-models" && trimmedSlug === "*") {
      nextPropErrors.slug = "项目调用模型代号不能为 *";
    }

    if (
      (resource === "provider-models" || resource === "project-models") &&
      !form.parentId.trim()
    ) {
      nextPropErrors.parentId =
        resource === "provider-models" ? "请选择所属提供商" : "请选择所属项目";
    }
    if (resource === "projects" && !form.apiKey.trim()) {
      nextPropErrors.apiKey = "Project Key 不能为空";
    }

    if (form.healthCheckEnabled && !form.childItems.some(m => m.id === form.healthCheckModelId && m.enabled !== false)) {
      nextPropErrors.healthCheckModelId = "请选择当前提供商已启用的检测模型";
    }
    if (Object.keys(nextPropErrors).length > 0) {
      setPropertyErrors(nextPropErrors);
      setActiveTab("properties");
      setErrorMsg("请先完善属性表单中的必填或格式错误项");
      window.setTimeout(() => {
        if (nextPropErrors.name) nameInputRef.current?.focus();
        else if (nextPropErrors.slug) slugInputRef.current?.focus();
        else if (nextPropErrors.apiKey) apiKeyInputRef.current?.focus();
      }, 20);
      return;
    }

    // Validate scripts metadata (slug non-empty & unique)
    const nextScriptErrors: Record<number, { slug?: string }> = {};
    const seenSlugs = new Map<string, number>();
    let firstBadScriptIdx = -1;
    form.scripts.forEach((unit, idx) => {
      const s = unit.slug.trim();
      if (!s) {
        nextScriptErrors[idx] = { slug: "脚本名不能为空" };
        if (firstBadScriptIdx < 0) firstBadScriptIdx = idx;
      } else {
        const lower = s.toLowerCase();
        const prevIdx = seenSlugs.get(lower);
        if (prevIdx !== undefined) {
          nextScriptErrors[idx] = { slug: "脚本名重复" };
          if (firstBadScriptIdx < 0) firstBadScriptIdx = idx;
        } else {
          seenSlugs.set(lower, idx);
        }
      }
    });

    if (firstBadScriptIdx >= 0) {
      setScriptErrors(nextScriptErrors);
      setActiveTab("scripts");
      setActiveScriptIdx(firstBadScriptIdx);
      setErrorMsg("脚本链存在空脚本名或重复脚本名，请修正后再保存");
      return;
    }

    setSaving(true);
    setErrorMsg("");
    const payload: Record<string, unknown> = {
      slug: trimmedSlug,
      name: trimmedName,
      icon: form.icon.trim(),
      enabled: form.enabled,
      scripts: toPayloadScripts(form.scripts),
      expectedRevision: form.expectedRevision,
    };
    if (mode === "edit") {
      payload.id = form.id;
    }
    if (resource === "provider-models") {
      payload.providerId = form.parentId.trim();
    } else if (resource === "project-models") {
      payload.projectId = form.parentId.trim();
    } else if (resource === "providers") {
      payload.healthCheckEnabled = form.healthCheckEnabled;
      payload.healthCheckModelId = form.healthCheckModelId || null;
      payload.apiKey = form.apiKey.trim();
      if (!form.apiKey.trim()) payload.clearApiKey = true;
    } else if (resource === "projects") {
      payload.apiKey = form.apiKey;
    }

    try {
      if (mode === "create") {
        await createCatalogItem(resource, payload, csrfToken);
        toast.success(`已新建${catalogTitles[resource]}：${String(payload.name)}`);
      } else {
        await updateCatalogItem(resource, payload, csrfToken);
        toast.success(`已保存${catalogTitles[resource]}：${String(payload.name)}`);
      }
      onSaved();
      onClose();
    } catch (err) {
      if (err instanceof CatalogError && err.status === 401) {
        handleUnauthorized();
        return;
      }
      const msg = catalogErrorMessage(err);
      setErrorMsg(msg);
      if (err instanceof CatalogError && (err.code === "script_compile_failed" || msg.includes("script"))) {
        setActiveTab("scripts");
        setValidation({ ok: false, message: msg });
      }
    } finally {
      setSaving(false);
    }
  }, [csrfToken, form, handleUnauthorized, mode, onClose, onSaved, resource]);

  async function handleDelete() {
    setSaving(true);
    setErrorMsg("");
    const params = new URLSearchParams({ id: form.id });
    if (form.expectedRevision !== undefined) {
      params.set("expected_revision", String(form.expectedRevision));
    }
    try {
      await deleteCatalogItem(resource, params.toString(), csrfToken);
      toast.success(`已删除 ${form.name || form.slug}`);
      setDeleteConfirmOpen(false);
      onSaved();
      onClose();
    } catch (err) {
      if (err instanceof CatalogError && err.status === 401) {
        handleUnauthorized();
        return;
      }
      setErrorMsg(catalogErrorMessage(err));
      setDeleteConfirmOpen(false);
    } finally {
      setSaving(false);
    }
  }

  const hasScriptIssue =
    Object.keys(scriptErrors).length > 0 || (validation !== null && !validation.ok);

  return (
    <>
      <Dialog
        open
        onOpenChange={(nextOpen) => {
          if (!nextOpen) {
            requestClose();
          }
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
          onEscapeKeyDown={(event) => {
            const active = document.activeElement;
            if (
              active?.closest(".monaco-editor") ||
              document.querySelector('[data-icon-picker-modal="true"]')
            ) {
              event.preventDefault();
            }
          }}
          onPointerDownOutside={(event) => {
            const target = event.target as HTMLElement | null;
            if (
              target?.closest(".monaco-editor") ||
              target?.closest('[data-icon-picker-modal="true"]') ||
              document.querySelector('[data-icon-picker-modal="true"]')
            ) {
              event.preventDefault();
            }
          }}
          onInteractOutside={(event) => {
            const target = event.target as HTMLElement | null;
            if (
              target?.closest(".monaco-editor") ||
              target?.closest('[data-icon-picker-modal="true"]') ||
              document.querySelector('[data-icon-picker-modal="true"]')
            ) {
              event.preventDefault();
            }
          }}
          onKeyDown={(event) => {
            if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === "s") {
              event.preventDefault();
              if (!saving && !loadingEdit) {
                void handleSave();
              }
            }
          }}
        >
          {/* Custom Header matching reference style */}
          <DialogHeader className="flex-row flex-wrap items-center justify-between gap-3 border-b border-border/75 px-5 py-4 text-start">
            <div className="flex min-w-0 flex-1 items-center gap-3">
              <div className="flex size-10 shrink-0 items-center justify-center rounded-xl border border-border/80 bg-muted/30">
                <ResourceHeaderIcon resource={resource} />
              </div>
              <div className="min-w-0 flex-1 space-y-0.5">
                <DialogTitle className="truncate text-base font-semibold tracking-tight">
                  {mode === "create" ? "新建" : "编辑"}
                  {catalogTitles[resource]}
                </DialogTitle>
                <p className="truncate text-xs text-muted-foreground">
                  {resourceSubtitleMap[resource]}
                </p>
              </div>
              <DialogDescription className="sr-only">
                编辑{catalogTitles[resource]}属性配置与生命周期脚本
              </DialogDescription>
            </div>

            {/* Right Controls: Unsaved Badge + (Edit-only Mode Switcher & Entity Enable Switch) + Square Close Button */}
            <div className="flex shrink-0 items-center gap-2.5">
              {mode === "edit" && isDirty ? (
                <span className="inline-flex items-center gap-1.5 rounded-md border border-amber-500/30 bg-amber-500/10 px-2 py-1 text-xs font-medium text-amber-600 dark:text-amber-400">
                  <span className="size-1.5 rounded-full bg-amber-500" />
                  未保存修改
                </span>
              ) : null}

              {mode === "edit" ? (
                <>
                  {/* Segmented Tab: Properties | Scripts */}
                  <div
                    role="tablist"
                    aria-label="编辑模式切换"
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
                      属性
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
                      <span>脚本</span>
                      <Badge
                        variant={activeTab === "scripts" ? "secondary" : "outline"}
                        className="mono h-4 px-1.5 text-[10px] font-normal"
                      >
                        {form.scripts.length}
                      </Badge>
                      {hasScriptIssue ? (
                        <span className="size-1.5 rounded-full bg-destructive" />
                      ) : null}
                    </button>
                  </div>

                  {/* Entity Global Enable Switch */}
                  <label
                    className="flex h-9 cursor-pointer items-center gap-2 rounded-lg border border-border/80 bg-muted/25 px-3 text-xs select-none"
                    title="控制当前配置项是否启用"
                  >
                    <span
                      className={cn(
                        "size-1.5 rounded-full",
                        form.enabled ? "bg-emerald-500" : "bg-muted-foreground/50",
                      )}
                    />
                    <span className="hidden font-medium text-foreground/90 sm:inline">
                      {form.enabled ? "已启用" : "已停用"}
                    </span>
                    <Switch
                      size="sm"
                      checked={form.enabled}
                      aria-label="启用或停用当前配置"
                      onCheckedChange={(checked) => {
                        patchForm({ enabled: checked });
                      }}
                    />
                  </label>
                </>
              ) : null}

              {/* Bordered Square Close Button */}
              <button
                type="button"
                aria-label="关闭弹窗"
                onClick={requestClose}
                className="flex size-9 items-center justify-center rounded-lg border border-border/80 bg-muted/20 text-muted-foreground transition-colors hover:bg-muted/60 hover:text-foreground focus-visible:ring-2 focus-visible:ring-ring focus-visible:outline-none"
              >
                <X className="size-4" />
              </button>
            </div>
          </DialogHeader>

          {/* Main Content Body */}
          {loadingEdit ? (
            <div className="flex-1 space-y-4 p-6">
              <Skeleton className="mx-auto h-20 max-w-3xl rounded-xl" />
              <Skeleton className="mx-auto h-44 max-w-3xl rounded-xl" />
            </div>
          ) : mode === "edit" && result && !result.data ? (
            <div className="p-6">
              <Alert variant="destructive">
                <AlertTitle>加载配置详情失败</AlertTitle>
                <AlertDescription className="flex items-center gap-3 pt-1">
                  <span>{catalogErrorMessage(result.error)}</span>
                  <Button
                    type="button"
                    variant="outline"
                    size="sm"
                    onClick={() => {
                      setAttempt((v) => v + 1);
                    }}
                  >
                    重试
                  </Button>
                </AlertDescription>
              </Alert>
            </div>
          ) : mode === "create" || activeTab === "properties" ? (
            <div className="min-h-0 flex-1 overflow-y-auto px-5 py-5">
              <CatalogPropertiesPane
                resource={resource}
                mode={mode}
                form={form}
                errors={propertyErrors}
                parentChoices={parentChoices}
                parentSummary={form.parentSummary}
                childItems={form.childItems}
                position={form.position}
                scriptCount={form.scripts.length}
                derivedHooks={form.derivedHooks}
                derivedTags={form.derivedTags}
                nameInputRef={nameInputRef}
                slugInputRef={slugInputRef}
                apiKeyInputRef={apiKeyInputRef}
                onChange={patchForm}
                onGenerateProjectKey={() => {
                  patchForm({ apiKey: generateProjectKey() });
                  toast.success(
                    mode === "create"
                      ? "已生成随机 API Key"
                      : "已生成轮换密钥，保存后原密钥 10 分钟内仍有效",
                  );
                }}
                onOpenScripts={() => {
                  setActiveTab("scripts");
                }}
              />
            </div>
          ) : (
            <CatalogScriptsPane
              resource={resource}
              scripts={form.scripts}
              activeIdx={activeScriptIdx}
              validation={validation}
              validating={validating}
              scriptErrors={scriptErrors}
              onSelectScript={setActiveScriptIdx}
              onAddScript={addScript}
              onUpdateScript={updateScript}
              onRemoveScript={removeScript}
              onReorderScripts={reorderScripts}
              onUploadFiles={(files) => {
                void handleUploadFiles(files);
              }}
              onValidate={() => {
                void handleValidate();
              }}
              onSaveShortcut={() => {
                if (!saving) {
                  void handleSave();
                }
              }}
              onDismissValidation={() => {
                setValidation(null);
              }}
            />
          )}

          {/* Remote Conflict Banner (no internal revision numbers shown) */}
          {remoteConflict ? (
            <div className="flex items-center justify-between gap-2 border-t border-border/75 bg-amber-500/10 px-5 py-2 text-xs text-amber-700 dark:text-amber-300">
              <span>配置已被其他会话更新，当前表单包含未保存修改。</span>
              <Button
                type="button"
                variant="outline"
                size="sm"
                className="h-7 text-xs"
                onClick={() => {
                  setRemoteConflict(false);
                  setAttempt((a) => a + 1);
                }}
              >
                放弃修改并重载
              </Button>
            </div>
          ) : null}

          {errorMsg ? (
            <div className="border-t border-border/75 bg-destructive/5 px-5 py-2 text-xs text-destructive">
              {errorMsg}
            </div>
          ) : null}

          {/* Clean Footer */}
          <DialogFooter className="flex-row items-center justify-between border-t border-border/75 px-5 py-3 sm:justify-between">
            <div>
              {mode === "edit" ? (
                <Button
                  type="button"
                  variant="ghost"
                  size="sm"
                  className="text-destructive hover:bg-destructive/10 hover:text-destructive"
                  disabled={saving || loadingEdit}
                  onClick={() => {
                    setDeleteConfirmOpen(true);
                  }}
                >
                  删除
                </Button>
              ) : null}
            </div>
            <div className="flex items-center gap-2">
              <Button type="button" variant="outline" size="sm" onClick={requestClose}>
                取消
              </Button>
              <Button
                type="button"
                size="sm"
                disabled={saving || loadingEdit}
                onClick={() => {
                  void handleSave();
                }}
              >
                {saving
                  ? mode === "create"
                    ? "创建中…"
                    : "保存中…"
                  : mode === "create"
                    ? "创建"
                    : "保存配置"}
              </Button>
            </div>
          </DialogFooter>
        </DialogContent>
      </Dialog>

      {/* Upload Conflict Dialog */}
      <Dialog
        open={pendingConflicts.length > 0}
        onOpenChange={(open) => {
          if (!open) setPendingConflicts([]);
        }}
      >
        <DialogContent className="sm:max-w-md">
          <DialogHeader>
            <DialogTitle>发现同名脚本</DialogTitle>
            <DialogDescription>
              导入的脚本中以下脚本名已存在于当前脚本链：{" "}
              <span className="mono font-medium text-foreground">
                {pendingConflicts.map((c) => c.slug).join(", ")}
              </span>
              。请选择处理方式：
            </DialogDescription>
          </DialogHeader>
          <DialogFooter className="gap-2 sm:justify-end">
            <Button
              type="button"
              variant="outline"
              size="sm"
              onClick={() => {
                resolveConflicts("rename");
              }}
            >
              保留两者（自动重命名）
            </Button>
            <Button
              type="button"
              size="sm"
              onClick={() => {
                resolveConflicts("overwrite");
              }}
            >
              覆盖现有代码
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>

      <ConfirmDialog
        open={deleteConfirmOpen}
        onOpenChange={setDeleteConfirmOpen}
        title={`删除${catalogTitles[resource]}`}
        desc={`确认永久删除「${form.name || form.slug}」吗？此操作无法撤销。`}
        confirmText="确认删除"
        destructive
        isLoading={saving}
        handleConfirm={() => {
          void handleDelete();
        }}
      />

      <ConfirmDialog
        open={discardConfirmOpen}
        onOpenChange={setDiscardConfirmOpen}
        title="放弃未保存的修改？"
        desc="当前配置或脚本有尚未保存的更改，关闭弹窗将丢失这些编辑内容。"
        confirmText="放弃修改"
        destructive
        handleConfirm={() => {
          setDiscardConfirmOpen(false);
          onClose();
        }}
      />
    </>
  );
}
