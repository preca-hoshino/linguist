import { useCallback, useEffect, useMemo, useState } from "react";
import { Link, useLocation, useNavigate, useSearchParams } from "react-router";
import { FlaskConical, Globe, Plus } from "lucide-react";
import { useTranslation } from "react-i18next";
import { toast } from "sonner";
import type { TFunction } from "i18next";
import { useAuth } from "@/context/auth-provider";
import { useErrorToast } from "@/hooks/use-error-toast";
import { useRealtime } from "@/context/realtime-provider";
import { ConfirmDialog } from "@/components/confirm-dialog";
import { type DataTableFilterConfig } from "@/components/data-table";
import { GithubLink } from "@/components/github-link";
import { LanguageSwitch } from "@/components/language-switch";
import { Header } from "@/components/layout/header";
import { Main } from "@/components/layout/main";
import { LobeIcon } from "@/components/lobe-icon";
import { ProfileDropdown } from "@/components/profile-dropdown";
import { QuickConnectButton } from "@/components/quick-connect/quick-connect-button";
import { RealtimeStatusBadge } from "@/components/realtime-status-badge";
import { Search } from "@/components/search";
import { ThemeSwitch } from "@/components/theme-switch";
import { Button } from "@/components/ui/button";
import {
  batchCatalogItems,
  CatalogError,
  catalogErrorMessage,
  deleteCatalogItem,
  getCatalogStatus,
  listCatalog,
  reorderCatalogItems,
} from "./api";
import { CatalogDialog } from "./components/catalog-dialog";
import { HistoryContext, RangeSelect, useHealthHistory } from "./components/health-history";
import { RouteSimulatorDialog } from "./components/route-simulator-dialog";
import { CatalogTable } from "./components/catalog-table";
import { isModelType, MODEL_TYPE_LIST, MODEL_TYPE_META } from "./model-types";
import { cn } from "@/lib/utils";
import {
  catalogDetailPath,
  catalogPath,
  useCatalogQuery,
  type CatalogBatchAction,
  type CatalogResource,
  type ListItems,
  type ModelType,
  type NamedItem,
  type ParentItem,
} from "./types";

function withSearch(path: string, params: URLSearchParams) {
  const query = params.toString();
  return query ? `${path}?${query}` : path;
}

function ownerId(item: NamedItem | ListItems[CatalogResource]) {
  if ("providerId" in item) return item.providerId;
  if ("projectId" in item) return item.projectId;
  return "";
}

function copyParameters(source: URLSearchParams, keys: readonly string[]) {
  const copy = new URLSearchParams();
  for (const key of keys) {
    const value = source.get(key);
    if (value) copy.set(key, value);
  }
  return copy;
}

function catalogMeta(resource: CatalogResource, t: TFunction): { title: string; description: string } {
  switch (resource) {
    case "providers":
      return { title: t("catalog.titles.providers"), description: t("catalog.descriptions.providers") };
    case "provider-models":
      return {
        title: t("catalog.titles.provider-models"),
        description: t("catalog.descriptions.provider-models"),
      };
    case "projects":
      return { title: t("catalog.titles.projects"), description: t("catalog.descriptions.projects") };
    case "project-models":
      return {
        title: t("catalog.titles.project-models"),
        description: t("catalog.descriptions.project-models"),
      };
    case "routes":
      return { title: t("catalog.titles.routes"), description: t("catalog.descriptions.routes") };
  }
}

interface CatalogPageProps<K extends CatalogResource> {
  resource: K;
}

export function CatalogPage<K extends CatalogResource>({ resource }: CatalogPageProps<K>) {
  const { t } = useTranslation();
  const { csrfToken, handleUnauthorized } = useAuth();
  const { onEvent } = useRealtime();
  const [parameters, setParameters] = useSearchParams();
  const navigate = useNavigate();
  const location = useLocation();
  const [attempt, setAttempt] = useState(0);
  const [isMutating, setIsMutating] = useState(false);

  const [deleteTarget, setDeleteTarget] = useState<ListItems[K] | null>(null);
  const [bulkDeleteState, setBulkDeleteState] = useState<{
    ids: string[];
    resetSelection: () => void;
  } | null>(null);
  const [parentChoices, setParentChoices] = useState<ParentItem[]>([]);
  const [simulatorOpen, setSimulatorOpen] = useState(false);

  const path = catalogPath(resource);
  const supportsModelTypeTabs =
    resource === "provider-models" ||
    resource === "project-models" ||
    resource === "routes";
  const parentFilterKey =
    resource === "provider-models"
      ? "provider_id"
      : resource === "project-models"
        ? "project_id"
        : null;

  const filterKeys = useMemo(() => {
    const keys: string[] = ["q", "enabled"];
    if (parentFilterKey) keys.push(parentFilterKey);
    if (supportsModelTypeTabs) keys.push("model_type");
    return keys;
  }, [parentFilterKey, supportsModelTypeTabs]);

  const filterParameters = copyParameters(parameters, filterKeys);
  const listParameters = copyParameters(parameters, [...filterKeys, "page", "page_size"]);
  const listQuery = listParameters.toString();

  const urlQ = parameters.get("q") ?? "";
  const urlEnabled = parameters.get("enabled") ?? "";
  const urlParentId = parentFilterKey ? (parameters.get(parentFilterKey) ?? "") : "";
  const urlModelType = supportsModelTypeTabs ? (parameters.get("model_type") ?? "") : "";
  const defaultCreateModelType: ModelType | undefined = isModelType(urlModelType)
    ? urlModelType
    : undefined;
  const page = Math.max(1, Number(parameters.get("page") ?? "1") || 1);
  const pageSize = Math.max(1, Math.min(100, Number(parameters.get("page_size") ?? "25") || 25));

  const editId = parameters.get("edit");
  const isNew = parameters.get("new") === "1";
  const dialogTabParam = parameters.get("tab");
  const initialScriptId = parameters.get("script") ?? undefined;
  const initialDialogTab = dialogTabParam === "scripts" ? "scripts" : "properties";

  const [searchInput, setSearchInput] = useState(urlQ);

  useEffect(() => {
    setSearchInput(urlQ);
  }, [urlQ]);

  useEffect(() => {
    if (searchInput === urlQ) return undefined;
    const timer = window.setTimeout(() => {
      const next = new URLSearchParams(filterParameters);
      const trimmed = searchInput.trim();
      if (trimmed) {
        next.set("q", trimmed);
      } else {
        next.delete("q");
      }
      if (pageSize !== 25) next.set("page_size", String(pageSize));
      setParameters(next, { replace: true });
    }, 280);
    return () => {
      window.clearTimeout(timer);
    };
  }, [filterParameters, pageSize, searchInput, setParameters, urlQ]);

  useEffect(() => {
    if (resource !== "provider-models" && resource !== "project-models") {
      setParentChoices([]);
      return undefined;
    }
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
  }, [resource, attempt]);

  const request = useCallback(
    (signal: AbortSignal) => listCatalog(resource, listQuery, signal),
    [listQuery, resource],
  );
  const requestStatus = useCallback((signal: AbortSignal) => getCatalogStatus(signal), []);
  const queryResult = useCatalogQuery(request, attempt);
  const statusResult = useCatalogQuery(requestStatus, attempt);
  const status = statusResult.data;
  const pageData = queryResult.data;
  const history = useHealthHistory(resource, pageData?.items.map(item => item.id).join(",") ?? "", pageData?.revision);

  useEffect(() => {
    if (
      (queryResult.error instanceof CatalogError && queryResult.error.status === 401) ||
      (statusResult.error instanceof CatalogError && statusResult.error.status === 401)
    ) {
      handleUnauthorized();
    }
  }, [queryResult.error, statusResult.error, handleUnauthorized]);

  const refresh = useCallback(() => {
    setAttempt((value) => value + 1);
  }, []);

  useEffect(() => {
    return onEvent("catalog.changed", (data) => {
      const rev =
        typeof data === "object" && data !== null && "revision" in data
          ? (data as { revision?: unknown }).revision
          : undefined;
      if (typeof rev === "number" && status && rev === status.revision) {
        return;
      }
      refresh();
    });
  }, [onEvent, refresh, status]);

  const editPath = useCallback(
    (item: ListItems[K], tab?: "properties" | "scripts") => {
      const next = new URLSearchParams(listParameters);
      next.set("edit", item.id);
      if (tab === "scripts") {
        next.set("tab", "scripts");
      } else {
        next.delete("tab");
      }
      return withSearch(path, next);
    },
    [listParameters, path],
  );

  function createPath() {
    const next = new URLSearchParams(listParameters);
    next.set("new", "1");
    return withSearch(path, next);
  }

  const scopedParentId = urlParentId || undefined;

  const canReorder =
    resource === "routes" &&
    Boolean(pageData) &&
    !urlQ &&
    !urlEnabled &&
    !urlModelType &&
    pageData?.page === 1 &&
    !pageData.hasNext;

  const submitOrder = useCallback(
    async (reordered: ListItems[K][], parentFallback?: string) => {
      if (!pageData) return;
      setIsMutating(true);
      try {
        await reorderCatalogItems(
          resource,
          {
            parentId: scopedParentId ?? (parentFallback || undefined),
            orderedIds: reordered.map((entry) => entry.id),
            expectedRevision: pageData.revision,
          },
          csrfToken,
        );
        toast.success(t("catalog.reorderedToast"));
        refresh();
      } catch (err) {
        if (err instanceof CatalogError && err.status === 401) {
          handleUnauthorized();
          return;
        }
        toast.error(catalogErrorMessage(err));
      } finally {
        setIsMutating(false);
      }
    },
    [csrfToken, handleUnauthorized, pageData, refresh, resource, scopedParentId, t],
  );

  const handleMove = useCallback(
    async (item: ListItems[K], delta: -1 | 1) => {
      if (!pageData) return;
      const items = pageData.items;
      const idx = items.findIndex(
        (entry) => entry.id === item.id && ownerId(entry) === ownerId(item),
      );
      const targetIdx = idx + delta;
      if (idx < 0 || targetIdx < 0 || targetIdx >= items.length) return;
      const reordered = [...items];
      const [moved] = reordered.splice(idx, 1);
      if (!moved) return;
      reordered.splice(targetIdx, 0, moved);
      await submitOrder(reordered, ownerId(item));
    },
    [pageData, submitOrder],
  );

  const handleReorderDrag = useCallback(
    (fromIndex: number, toIndex: number) => {
      if (!pageData) return;
      const items = pageData.items;
      if (fromIndex < 0 || toIndex < 0 || fromIndex >= items.length || toIndex >= items.length) {
        return;
      }
      const reordered = [...items];
      const [moved] = reordered.splice(fromIndex, 1);
      if (!moved) return;
      reordered.splice(toIndex, 0, moved);
      void submitOrder(reordered, ownerId(moved));
    },
    [pageData, submitOrder],
  );

  const handleToggleEnabled = useCallback(
    async (item: ListItems[K]) => {
      if (!pageData) return;
      const action: CatalogBatchAction = item.enabled ? "disable" : "enable";
      setIsMutating(true);
      try {
        await batchCatalogItems(
          resource,
          { ids: [item.id], action, expectedRevision: pageData.revision },
          csrfToken,
        );
        const displayName = item.name || item.slug || item.id;
        toast.success(
          item.enabled
            ? t("catalog.disabledToast", { name: displayName })
            : t("catalog.enabledToast", { name: displayName }),
        );
        refresh();
      } catch (err) {
        if (err instanceof CatalogError && err.status === 401) {
          handleUnauthorized();
          return;
        }
        toast.error(catalogErrorMessage(err));
      } finally {
        setIsMutating(false);
      }
    },
    [csrfToken, handleUnauthorized, pageData, refresh, resource, t],
  );

  const handleConfirmDelete = useCallback(async () => {
    if (!deleteTarget || !pageData) return;
    setIsMutating(true);
    const params = new URLSearchParams({
      id: deleteTarget.id,
      expected_revision: String(pageData.revision),
    });
    try {
      await deleteCatalogItem(resource, params.toString(), csrfToken);
      const displayName = deleteTarget.name || deleteTarget.slug || deleteTarget.id;
      toast.success(t("catalog.deletedToast", { name: displayName }));
      setDeleteTarget(null);
      refresh();
    } catch (err) {
      if (err instanceof CatalogError && err.status === 401) {
        handleUnauthorized();
        return;
      }
      toast.error(catalogErrorMessage(err));
      setDeleteTarget(null);
    } finally {
      setIsMutating(false);
    }
  }, [csrfToken, deleteTarget, handleUnauthorized, pageData, refresh, resource, t]);

  const executeBatch = useCallback(
    async (ids: string[], action: CatalogBatchAction, resetSelection: () => void) => {
      if (!pageData || ids.length === 0) return;
      setIsMutating(true);
      try {
        const res = await batchCatalogItems(
          resource,
          { ids, action, expectedRevision: pageData.revision },
          csrfToken,
        );
        const count = res.affectedCount ?? ids.length;
        if (action === "enable") {
          toast.success(t("catalog.bulkEnabledToast", { count }));
        } else if (action === "disable") {
          toast.success(t("catalog.bulkDisabledToast", { count }));
        } else {
          toast.success(t("catalog.bulkDeletedToast", { count }));
          setBulkDeleteState(null);
        }
        resetSelection();
        refresh();
      } catch (err) {
        if (err instanceof CatalogError && err.status === 401) {
          handleUnauthorized();
          return;
        }
        toast.error(catalogErrorMessage(err));
        if (action === "delete") setBulkDeleteState(null);
      } finally {
        setIsMutating(false);
      }
    },
    [csrfToken, handleUnauthorized, pageData, refresh, resource, t],
  );

  const handleRequestBatch = useCallback(
    (ids: string[], action: CatalogBatchAction, resetSelection: () => void) => {
      if (action === "delete") {
        setBulkDeleteState({ ids, resetSelection });
        return;
      }
      void executeBatch(ids, action, resetSelection);
    },
    [executeBatch],
  );

  const filters = useMemo<ReadonlyArray<DataTableFilterConfig>>(() => {
    const list: DataTableFilterConfig[] = [];

    if (parentFilterKey && parentChoices.length > 0) {
      list.push({
        columnId: parentFilterKey,
        title:
          resource === "provider-models"
            ? t("catalog.filters.provider")
            : t("catalog.filters.project"),
        singleSelect: true,
        value: urlParentId ? [urlParentId] : [],
        onChange: (values) => {
          const next = new URLSearchParams(filterParameters);
          const selected = values[0];
          if (selected) {
            next.set(parentFilterKey, selected);
          } else {
            next.delete(parentFilterKey);
          }
          if (pageSize !== 25) next.set("page_size", String(pageSize));
          setParameters(next);
        },
        options: parentChoices.map((parent) => ({
          label: parent.name || parent.slug,
          sublabel: parent.slug,
          value: parent.id,
          renderIcon: () => (
            <LobeIcon
              key={`${parent.id}:${parent.icon}`}
              slug={parent.icon}
              label={parent.name || parent.slug}
              size={16}
            />
          ),
        })),
      });
    }

    if (supportsModelTypeTabs) {
      const counts = pageData?.typeCounts;
      list.push({
        columnId: "model_type",
        title: t("catalog.columns.modelType"),
        singleSelect: true,
        value: urlModelType ? [urlModelType] : [],
        onChange: (values) => {
          const next = new URLSearchParams(filterParameters);
          const selected = values[0];
          if (selected) {
            next.set("model_type", selected);
          } else {
            next.delete("model_type");
          }
          if (pageSize !== 25) next.set("page_size", String(pageSize));
          setParameters(next);
        },
        options: [
          ...(resource === "routes"
            ? [
                {
                  label: t("catalogExtras.modelTypes.globalShort"),
                  value: "global",
                  count: typeof counts?.global === "number" ? counts.global : undefined,
                  renderIcon: () => <Globe className="size-3.5 shrink-0 text-muted-foreground" />,
                },
              ]
            : []),
          ...MODEL_TYPE_LIST.map((mt) => {
            const meta = MODEL_TYPE_META[mt];
            const Icon = meta.icon;
            return {
              label: t(`catalogExtras.modelTypes.labels.${mt}` as never),
              value: mt,
              count: typeof counts?.[mt] === "number" ? counts[mt] : undefined,
              renderIcon: () => <Icon className={cn("size-3.5 shrink-0", meta.textClass)} />,
            };
          }),
        ],
      });
    }

    list.push({
      columnId: "enabled",
      title: t("catalog.filters.status"),
      singleSelect: true,
      value: urlEnabled ? [urlEnabled] : [],
      onChange: (values) => {
        const next = new URLSearchParams(filterParameters);
        const selected = values[0];
        if (selected) {
          next.set("enabled", selected);
        } else {
          next.delete("enabled");
        }
        if (pageSize !== 25) next.set("page_size", String(pageSize));
        setParameters(next);
      },
      options: [
        { label: t("common.enabled"), value: "true" },
        { label: t("common.disabled"), value: "false" },
      ],
    });

    return list;
  }, [
    filterParameters,
    pageData?.typeCounts,
    pageSize,
    parentChoices,
    parentFilterKey,
    resource,
    setParameters,
    supportsModelTypeTabs,
    t,
    urlEnabled,
    urlModelType,
    urlParentId,
  ]);

  const { title, description } = catalogMeta(resource, t);
  const detailParameters = new URLSearchParams();
  if (editId) detailParameters.set("id", editId);
  const detailQuery = detailParameters.toString();
  const isFiltered = Boolean(
    searchInput.trim() || urlQ || urlEnabled || urlParentId || urlModelType,
  );

  useErrorToast(
    t("catalog.loadFailed"),
    queryResult.error ? catalogErrorMessage(queryResult.error) : null,
  );

  return (
    <>
      <Header fixed>
        <Search className="me-auto" />
        <div className="flex items-center gap-2">
          <RealtimeStatusBadge />
          <QuickConnectButton />
          <GithubLink />
          <LanguageSwitch />
          <ThemeSwitch />
          <ProfileDropdown />
        </div>
      </Header>

      <Main className="flex min-w-0 flex-1 flex-col gap-4 sm:gap-6">
        <div className="flex flex-wrap items-end justify-between gap-3">
          <div>
            <h1 className="text-2xl font-bold tracking-tight">{title}</h1>
            <p className="text-sm text-muted-foreground">{description}</p>
          </div>
          <div className="flex items-center gap-2">
            <RangeSelect history={history} />
            {resource === "routes" ? (
              <Button
                type="button"
                variant="outline"
                size="sm"
                className="gap-1.5"
                onClick={() => {
                  setSimulatorOpen(true);
                }}
              >
                <FlaskConical className="size-4" />
                <span>{t("catalogExtras.simulator.openBtn")}</span>
              </Button>
            ) : null}
            <Button size="sm" className="gap-1.5" asChild>
            <Link to={createPath()}>
              <Plus className="size-4" />
              {t("catalog.createBtn", { title })}
            </Link>
            </Button>
          </div>
        </div>

        <HistoryContext.Provider value={history}>
          <CatalogTable
            resource={resource}
            items={pageData?.items ?? []}
            isLoading={queryResult.isInitialLoading}
            isFetching={queryResult.isFetching}
            isBusy={isMutating}
            searchValue={searchInput}
            onSearchChange={setSearchInput}
            filters={filters}
            isFiltered={isFiltered}
            onResetFilters={() => {
              setSearchInput("");
              const next = new URLSearchParams();
              if (pageSize !== 25) next.set("page_size", String(pageSize));
              setParameters(next);
            }}
            pageIndex={Math.max(0, (pageData?.page ?? page) - 1)}
            pageSize={pageData?.pageSize ?? pageSize}
            totalRows={pageData?.total ?? pageData?.items.length ?? 0}
            onPaginationChange={(nextPagination) => {
              const next = new URLSearchParams(filterParameters);
              const nextSize = nextPagination.pageSize;
              const nextPage = nextSize !== pageSize ? 1 : nextPagination.pageIndex + 1;
              if (nextPage > 1) next.set("page", String(nextPage));
              if (nextSize !== 25) next.set("page_size", String(nextSize));
              setParameters(next);
            }}
            editPath={editPath}
            detailPath={(item) => catalogDetailPath(resource, item.id)}
            itemKey={(item) => JSON.stringify([ownerId(item), item.id])}
            canReorder={canReorder}
            onMove={(item, delta) => {
              void handleMove(item, delta);
            }}
            onReorderDrag={handleReorderDrag}
            onToggleEnabled={(item) => {
              void handleToggleEnabled(item);
            }}
            onRequestDelete={(item) => {
              setDeleteTarget(item);
            }}
            onRequestBatch={handleRequestBatch}
          />
          </HistoryContext.Provider>
      </Main>

      {(editId || isNew) && pageData ? (
        <CatalogDialog
          key={isNew ? `new:${resource}:${urlModelType}` : `${detailQuery}:${initialDialogTab}:${initialScriptId ?? ""}`}
          resource={resource}
          mode={isNew ? "create" : "edit"}
          query={detailQuery}
          defaultParentId={scopedParentId}
          defaultModelType={defaultCreateModelType}
          initialTab={initialDialogTab}
          initialScriptId={initialScriptId}
          currentRevision={pageData.revision}
          onSaved={refresh}
          onClose={() => {
            if (location.state === "catalog-row") {
              void navigate(-1);
            } else {
              void navigate(withSearch(path, listParameters), { replace: true });
            }
          }}
        />
      ) : null}

      {resource === "routes" ? (
        <RouteSimulatorDialog
          open={simulatorOpen}
          onOpenChange={setSimulatorOpen}
          defaultModelType={defaultCreateModelType}
        />
      ) : null}

      <ConfirmDialog
        open={deleteTarget !== null}
        onOpenChange={(open) => {
          if (!open) setDeleteTarget(null);
        }}
        title={t("catalog.deleteTitle", { title })}
        desc={t("catalog.deleteDesc", {
          name: deleteTarget?.name || deleteTarget?.slug || deleteTarget?.id || "",
        })}
        confirmText={t("common.delete")}
        destructive
        isLoading={isMutating}
        handleConfirm={() => {
          void handleConfirmDelete();
        }}
      />

      <ConfirmDialog
        open={bulkDeleteState !== null}
        onOpenChange={(open) => {
          if (!open) setBulkDeleteState(null);
        }}
        title={t("catalog.bulkDeleteTitle", { title })}
        desc={t("catalog.bulkDeleteDesc", {
          count: bulkDeleteState?.ids.length ?? 0,
          title,
        })}
        confirmText={t("catalog.bulkDelete")}
        destructive
        isLoading={isMutating}
        handleConfirm={() => {
          if (bulkDeleteState) {
            void executeBatch(bulkDeleteState.ids, "delete", bulkDeleteState.resetSelection);
          }
        }}
      />
    </>
  );
}
