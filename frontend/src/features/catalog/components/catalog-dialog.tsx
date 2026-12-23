import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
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
import { useErrorToast } from "@/hooks/use-error-toast";
import { useRealtime } from "@/context/realtime-provider";
import { cn } from "@/lib/utils";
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
  getCatalogTitle,
  useCatalogRequest,
  type CatalogDialogTab,
  type CatalogResource,
  type DetailItems,
  type ModelType,
  type NamedItem,
  type ParentItem,
  type ScriptDraftItem,
  type ScriptItem,
  type ScriptScope,
  type ValidateScriptsResult,
} from "../types";
import { normalizeModelType } from "../model-types";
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
  defaultModelType?: ModelType,
  rev?: number,
): FullFormState {
  return {
    id: "",
    slug: "",
    name: "",
    icon: "",
    enabled: true,
    parentId: defaultParentId ?? "",
    modelType: defaultModelType ?? "chat",
    routeModelType: defaultModelType ?? null,
    allowedModelTypes: [],
    routeConfig: null,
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

  const modelType: ModelType =
    (resource === "provider-models" || resource === "project-models") && "modelType" in item
      ? normalizeModelType(item.modelType)
      : "chat";
  const routeModelType: ModelType | null =
    resource === "routes" && "modelType" in item && item.modelType
      ? normalizeModelType(item.modelType)
      : null;
  const allowedModelTypes: ModelType[] =
    resource === "projects" && "allowedModelTypes" in item && Array.isArray(item.allowedModelTypes)
      ? item.allowedModelTypes
      : [];
  const routeConfig =
    resource === "routes" && "routeConfig" in item ? (item.routeConfig ?? null) : null;

  return {
    id: item.id,
    slug: item.slug,
    name: item.name,
    icon: item.icon,
    enabled: item.enabled,
    parentId,
    modelType,
    routeModelType,
    allowedModelTypes,
    routeConfig,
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
    modelType: form.modelType,
    routeModelType: form.routeModelType,
    allowedModelTypes: form.allowedModelTypes,
    routeConfig: form.routeConfig,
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
      config: s.config ?? {},
      configVersion: s.configVersion ?? 1,
      secretValues: s.secretValues ?? {},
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
    config: s.config ?? {},
    configVersion: s.configVersion ?? 1,
    ...(s.secretValues && Object.keys(s.secretValues).length > 0
      ? { secretValues: s.secretValues }
      : {}),
  }));
}

interface CatalogDialogProps<K extends CatalogResource> {
  resource: K;
  mode: "create" | "edit";
  query: string;
  defaultParentId?: string;
  defaultModelType?: ModelType;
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
  defaultModelType,
  initialTab = "properties",
  initialScriptId,
  currentRevision,
  onSaved,
  onClose,
}: CatalogDialogProps<K>) {
  const { t } = useTranslation();
  const { csrfToken, handleUnauthorized } = useAuth();
  const { onEvent } = useRealtime();

  const [attempt, setAttempt] = useState(0);
  const [remoteConflict, setRemoteConflict] = useState(false);
  const [initialForm, setInitialForm] = useState<FullFormState>(() =>
    defaultForm(resource, defaultParentId, defaultModelType, currentRevision),
  );
  const [form, setForm] = useState<FullFormState>(() =>
    defaultForm(resource, defaultParentId, defaultModelType, currentRevision),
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
      if (initialScriptId && requestedIndex < 0) toast.error(t("catalogExtras.dialog.toastMissingScript"));
      setValidation(null);
      setPropertyErrors({});
      setScriptErrors({});
      setErrorMsg("");
    }
  }, [mode, resource, result?.data, initialScriptId, t]);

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
      name: t("catalogExtras.scriptsPane.unnamedScript", { index: idx }),
      enabled: true,
      code: createScriptTemplate(resource, template),
      config: {},
      configVersion: 1,
      hasInspector: template === "onInspector",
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
    toast(t("catalogExtras.dialog.toastDeletedScript", { name: removed.name || removed.slug }), {
      duration: 5000,
      action: {
        label: t("catalogExtras.dialog.undo"),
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
      toast.success(t("catalogExtras.dialog.toastImported", { count: directAdds.length }));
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
        ? t("catalogExtras.dialog.toastOverwritten", { count: pendingConflicts.length })
        : t("catalogExtras.dialog.toastSavedNew", { count: pendingConflicts.length }),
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
        toast.success(t("catalogExtras.dialog.toastValidated"));
      } else {
        toast.error(res.message || t("catalogExtras.dialog.toastValidateFailed"));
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
      nextPropErrors.name = t("catalogExtras.dialog.errNameRequired");
    }
    if (!trimmedSlug) {
      nextPropErrors.slug = t("catalogExtras.dialog.errSlugRequired");
    } else if (resource === "projects" && !/^[A-Za-z0-9_-]+$/.test(trimmedSlug)) {
      nextPropErrors.slug = t("catalogExtras.dialog.errSlugPattern");
    } else if (resource === "project-models" && trimmedSlug === "*") {
      nextPropErrors.slug = t("catalogExtras.dialog.errCallModelStar");
    }

    if (
      (resource === "provider-models" || resource === "project-models") &&
      !form.parentId.trim()
    ) {
      nextPropErrors.parentId =
        resource === "provider-models"
          ? t("catalogExtras.dialog.errParentProvider")
          : t("catalogExtras.dialog.errParentProject");
    }
    if (resource === "projects" && !form.apiKey.trim()) {
      nextPropErrors.apiKey = t("catalogExtras.dialog.errProjectKeyRequired");
    }

    if (
      form.healthCheckEnabled &&
      !form.childItems.some(
        (m) =>
          m.id === form.healthCheckModelId &&
          m.enabled !== false &&
          (m.modelType ?? "chat") === "chat",
      )
    ) {
      nextPropErrors.healthCheckModelId = t("catalogExtras.dialog.errHealthModel");
    }
    if (Object.keys(nextPropErrors).length > 0) {
      setPropertyErrors(nextPropErrors);
      setActiveTab("properties");
      setErrorMsg(t("catalogExtras.dialog.errFixProps"));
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
        nextScriptErrors[idx] = { slug: t("catalogExtras.dialog.errScriptSlugRequired") };
        if (firstBadScriptIdx < 0) firstBadScriptIdx = idx;
      } else {
        const lower = s.toLowerCase();
        const prevIdx = seenSlugs.get(lower);
        if (prevIdx !== undefined) {
          nextScriptErrors[idx] = { slug: t("catalogExtras.dialog.errScriptSlugDup") };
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
      setErrorMsg(t("catalogExtras.dialog.errFixScripts"));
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
      payload.modelType = form.modelType;
    } else if (resource === "project-models") {
      payload.projectId = form.parentId.trim();
      payload.modelType = form.modelType;
    } else if (resource === "providers") {
      payload.healthCheckEnabled = form.healthCheckEnabled;
      const isChatProbe = form.childItems.some(
        (m) => m.id === form.healthCheckModelId && (m.modelType ?? "chat") === "chat",
      );
      payload.healthCheckModelId = form.healthCheckModelId && isChatProbe ? form.healthCheckModelId : null;
      payload.apiKey = form.apiKey.trim();
      if (!form.apiKey.trim()) payload.clearApiKey = true;
    } else if (resource === "projects") {
      payload.apiKey = form.apiKey;
      payload.allowedModelTypes = form.allowedModelTypes;
    } else if (resource === "routes") {
      payload.modelType = form.routeModelType;
      payload.routeConfig = form.routeConfig;
    }

    const titleLabel = getCatalogTitle(resource);
    try {
      if (mode === "create") {
        await createCatalogItem(resource, payload, csrfToken);
        toast.success(t("catalogExtras.dialog.toastCreated", { title: titleLabel, name: String(payload.name) }));
      } else {
        await updateCatalogItem(resource, payload, csrfToken);
        toast.success(t("catalogExtras.dialog.toastSaved", { title: titleLabel, name: String(payload.name) }));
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
      if (
        err instanceof CatalogError &&
        (err.code === "script_compile_failed" || msg.includes("script"))
      ) {
        if (!msg.includes("config_validation_failed")) {
          setActiveTab("scripts");
        }
        setValidation({ ok: false, message: msg });
      }
    } finally {
      setSaving(false);
    }
  }, [csrfToken, form, handleUnauthorized, mode, onClose, onSaved, resource, t]);

  async function handleDelete() {
    setSaving(true);
    setErrorMsg("");
    const params = new URLSearchParams({ id: form.id });
    if (form.expectedRevision !== undefined) {
      params.set("expected_revision", String(form.expectedRevision));
    }
    try {
      await deleteCatalogItem(resource, params.toString(), csrfToken);
      toast.success(t("catalogExtras.dialog.toastDeleted", { name: form.name || form.slug }));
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
  const editLoadError =
    mode === "edit" && result && !result.data ? catalogErrorMessage(result.error) : null;

  useErrorToast(t("catalogExtras.dialog.loadFailed"), editLoadError);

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
                  {mode === "create" ? t("catalogExtras.dialog.createPrefix") : t("catalogExtras.dialog.editPrefix")}
                  {getCatalogTitle(resource)}
                </DialogTitle>
                <p className="truncate text-xs text-muted-foreground">
                  {t(`catalogExtras.subtitles.${resource}` as never)}
                </p>
              </div>
              <DialogDescription className="sr-only">
                {t("catalogExtras.dialog.srDesc", { title: getCatalogTitle(resource) })}
              </DialogDescription>
            </div>

            {/* Right Controls: Unsaved Badge + (Edit-only Mode Switcher & Entity Enable Switch) + Square Close Button */}
            <div className="flex shrink-0 items-center gap-2.5">
              {mode === "edit" && isDirty ? (
                <span className="inline-flex items-center gap-1.5 rounded-md border border-amber-500/30 bg-amber-500/10 px-2 py-1 text-xs font-medium text-amber-600 dark:text-amber-400">
                  <span className="size-1.5 rounded-full bg-amber-500" />
                  {t("catalogExtras.dialog.unsaved")}
                </span>
              ) : null}

              {mode === "edit" ? (
                <>
                  {/* Segmented Tab: Properties | Scripts */}
                  <div
                    role="tablist"
                    aria-label={t("catalogExtras.dialog.modeSwitchAria")}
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
                      {t("catalogExtras.dialog.properties")}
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
                      <span>{t("catalogExtras.dialog.scripts")}</span>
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
                    title={t("catalogExtras.dialog.enableTooltip")}
                  >
                    <span
                      className={cn(
                        "size-1.5 rounded-full",
                        form.enabled ? "bg-emerald-500" : "bg-muted-foreground/50",
                      )}
                    />
                    <span className="hidden font-medium text-foreground/90 sm:inline">
                      {form.enabled ? t("common.enabled") : t("common.disabled")}
                    </span>
                    <Switch
                      size="sm"
                      checked={form.enabled}
                      aria-label={t("catalogExtras.dialog.enableAria")}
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
                aria-label={t("catalogExtras.dialog.closeAria")}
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
            <div className="flex flex-1 flex-col items-center justify-center gap-3 p-6 text-center">
              <p className="text-sm text-muted-foreground">{catalogErrorMessage(result.error)}</p>
              <Button
                type="button"
                variant="outline"
                size="sm"
                onClick={() => {
                  setAttempt((v) => v + 1);
                }}
              >
                {t("catalogExtras.dialog.retry")}
              </Button>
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
                scope={scriptScopeByResource[resource]}
                scripts={form.scripts}
                nameInputRef={nameInputRef}
                slugInputRef={slugInputRef}
                apiKeyInputRef={apiKeyInputRef}
                onChange={patchForm}
                onGenerateProjectKey={() => {
                  patchForm({ apiKey: generateProjectKey() });
                  toast.success(
                    mode === "create"
                      ? t("catalogExtras.dialog.toastKeyGenerated")
                      : t("catalogExtras.dialog.toastKeyRotated"),
                  );
                }}
                onOpenScripts={() => {
                  setActiveTab("scripts");
                }}
                onExportRouteScript={(tsCode) => {
                  const existingSlugs = new Set(form.scripts.map((s) => s.slug.trim().toLowerCase()));
                  const slug = uniqueScriptSlug("declarative-route", existingSlugs);
                  const unit: ScriptDraftItem = {
                    id: "",
                    clientKey: createClientKey(),
                    slug,
                    name: t("catalogExtras.routeConfig.exportedScriptName"),
                    enabled: true,
                    code: tsCode,
                    config: {},
                    configVersion: 1,
                  };
                  const nextIdx = form.scripts.length;
                  setForm((prev) => ({
                    ...prev,
                    routeConfig: null,
                    scripts: [...prev.scripts, unit],
                  }));
                  setActiveScriptIdx(nextIdx);
                  setActiveTab("scripts");
                  setValidation(null);
                }}
                onUpdateScript={updateScript}
                onEditScript={(idx) => {
                  setActiveScriptIdx(idx);
                  setActiveTab("scripts");
                }}
              />
            </div>
          ) : (
            <CatalogScriptsPane
              resource={resource}
              scope={scriptScopeByResource[resource]}
              entityId={form.id || undefined}
              entityDraft={{
                id: form.id,
                slug: form.slug,
                name: form.name,
                icon: form.icon,
                enabled: form.enabled,
              }}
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
              <span>{t("catalogExtras.dialog.conflictBanner")}</span>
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
                {t("catalogExtras.dialog.discardAndReload")}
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
                  {t("common.delete")}
                </Button>
              ) : null}
            </div>
            <div className="flex items-center gap-2">
              <Button type="button" variant="outline" size="sm" onClick={requestClose}>
                {t("common.cancel")}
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
                    ? t("catalogExtras.dialog.creating")
                    : t("catalogExtras.dialog.saving")
                  : mode === "create"
                    ? t("catalogExtras.dialog.createBtn")
                    : t("catalogExtras.dialog.saveBtn")}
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
            <DialogTitle>{t("catalogExtras.dialog.uploadConflictTitle")}</DialogTitle>
            <DialogDescription>
              {t("catalogExtras.dialog.uploadConflictDescPrefix")}
              <span className="mono font-medium text-foreground">
                {pendingConflicts.map((c) => c.slug).join(", ")}
              </span>
              {t("catalogExtras.dialog.uploadConflictDescSuffix")}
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
              {t("catalogExtras.dialog.keepBoth")}
            </Button>
            <Button
              type="button"
              size="sm"
              onClick={() => {
                resolveConflicts("overwrite");
              }}
            >
              {t("catalogExtras.dialog.overwriteExisting")}
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>

      <ConfirmDialog
        open={deleteConfirmOpen}
        onOpenChange={setDeleteConfirmOpen}
        title={t("catalogExtras.dialog.deleteTitle", { title: getCatalogTitle(resource) })}
        desc={t("catalogExtras.dialog.deleteDesc", { name: form.name || form.slug })}
        confirmText={t("catalogExtras.dialog.deleteConfirm")}
        destructive
        isLoading={saving}
        handleConfirm={() => {
          void handleDelete();
        }}
      />

      <ConfirmDialog
        open={discardConfirmOpen}
        onOpenChange={setDiscardConfirmOpen}
        title={t("catalogExtras.dialog.discardTitle")}
        desc={t("catalogExtras.dialog.discardDesc")}
        confirmText={t("catalogExtras.dialog.discardConfirm")}
        destructive
        handleConfirm={() => {
          setDiscardConfirmOpen(false);
          onClose();
        }}
      />
    </>
  );
}
