import { useCallback, useEffect, useMemo, useState } from "react";
import { Link, useLocation, useNavigate, useSearchParams } from "react-router";
import { AlertTriangle, Plus, RefreshCw } from "lucide-react";
import { useTranslation } from "react-i18next";
import { toast } from "sonner";
import type { TFunction } from "i18next";
import { useAuth } from "@/context/auth-provider";
import { useRealtime } from "@/context/realtime-provider";
import { ConfirmDialog } from "@/components/confirm-dialog";
import { type DataTableFilterConfig } from "@/components/data-table";
import { GithubLink } from "@/components/github-link";
import { LanguageSwitch } from "@/components/language-switch";
import { Header } from "@/components/layout/header";
import { Main } from "@/components/layout/main";
import { LobeIcon } from "@/components/lobe-icon";
import { ProfileDropdown } from "@/components/profile-dropdown";
import { RealtimeStatusBadge } from "@/components/realtime-status-badge";
import { Search } from "@/components/search";
import { ThemeSwitch } from "@/components/theme-switch";
import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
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
import { CatalogTable } from "./components/catalog-table";
import {
  catalogPath,
  useCatalogQuery,
  type CatalogBatchAction,
  type CatalogResource,
  type ListItems,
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
  const [actionError, setActionError] = useState("");
  const [isMutating, setIsMutating] = useState(false);

  const [deleteTarget, setDeleteTarget] = useState<ListItems[K] | null>(null);
  const [bulkDeleteState, setBulkDeleteState] = useState<{
    ids: string[];
    resetSelection: () => void;
  } | null>(null);
  const [parentChoices, setParentChoices] = useState<ParentItem[]>([]);

  const path = catalogPath(resource);
  const parentFilterKey =
    resource === "provider-models"
      ? "provider_id"
      : resource === "project-models"
        ? "project_id"
        : null;

  const filterKeys = useMemo(
    () =>
      parentFilterKey
        ? (["q", "enabled", parentFilterKey] as const)
        : (["q", "enabled"] as const),
    [parentFilterKey],
  );

  const filterParameters = copyParameters(parameters, filterKeys);
  const listParameters = copyParameters(parameters, [...filterKeys, "page", "page_size"]);
  const listQuery = listParameters.toString();

  const urlQ = parameters.get("q") ?? "";
  const urlEnabled = parameters.get("enabled") ?? "";
  const urlParentId = parentFilterKey ? (parameters.get(parentFilterKey) ?? "") : "";
  const page = Math.max(1, Number(parameters.get("page") ?? "1") || 1);
  const pageSize = Math.max(1, Math.min(100, Number(parameters.get("page_size") ?? "25") || 25));

  const editId = parameters.get("edit");
  const isNew = parameters.get("new") === "1";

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

  useEffect(() => {
    if (
      (queryResult.error instanceof CatalogError && queryResult.error.status === 401) ||
      (statusResult.error instanceof CatalogError && statusResult.error.status === 401)
    ) {
      handleUnauthorized();
    }
  }, [queryResult.error, statusResult.error, handleUnauthorized]);

  const refresh = useCallback(() => {
    setActionError("");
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
    (item: ListItems[K]) => {
      const next = new URLSearchParams(listParameters);
      next.set("edit", item.id);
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
    Boolean(pageData) &&
    !urlQ &&
    !urlEnabled &&
    pageData?.page === 1 &&
    !pageData.hasNext &&
    (resource === "providers" ||
      resource === "projects" ||
      resource === "routes" ||
      Boolean(scopedParentId));

  const submitOrder = useCallback(
    async (reordered: ListItems[K][], parentFallback?: string) => {
      if (!pageData) return;
      setActionError("");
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
        const msg = catalogErrorMessage(err);
        setActionError(msg);
        toast.error(msg);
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
      setActionError("");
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
        const msg = catalogErrorMessage(err);
        setActionError(msg);
        toast.error(msg);
      } finally {
        setIsMutating(false);
      }
    },
    [csrfToken, handleUnauthorized, pageData, refresh, resource, t],
  );

  const handleConfirmDelete = useCallback(async () => {
    if (!deleteTarget || !pageData) return;
    setActionError("");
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
      const msg = catalogErrorMessage(err);
      setActionError(msg);
      toast.error(msg);
      setDeleteTarget(null);
    } finally {
      setIsMutating(false);
    }
  }, [csrfToken, deleteTarget, handleUnauthorized, pageData, refresh, resource, t]);

  const executeBatch = useCallback(
    async (ids: string[], action: CatalogBatchAction, resetSelection: () => void) => {
      if (!pageData || ids.length === 0) return;
      setActionError("");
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
        const msg = catalogErrorMessage(err);
        setActionError(msg);
        toast.error(msg);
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
    pageSize,
    parentChoices,
    parentFilterKey,
    resource,
    setParameters,
    t,
    urlEnabled,
    urlParentId,
  ]);

  const { title, description } = catalogMeta(resource, t);
  const detailParameters = new URLSearchParams();
  if (editId) detailParameters.set("id", editId);
  const detailQuery = detailParameters.toString();
  const revisionMismatch = Boolean(status && status.revision !== status.loadedRevision);
  const isFiltered = Boolean(searchInput.trim() || urlQ || urlEnabled || urlParentId);

  return (
    <>
      <Header fixed>
        <Search className="me-auto" />
        <div className="flex items-center gap-2">
          <RealtimeStatusBadge />
          <GithubLink />
          <LanguageSwitch />
          <ThemeSwitch />
          <ProfileDropdown />
        </div>
      </Header>

      <Main className="flex flex-1 flex-col gap-4 sm:gap-6">
        <div className="flex flex-wrap items-end justify-between gap-3">
          <div>
            <h1 className="text-2xl font-bold tracking-tight">{title}</h1>
            <p className="text-sm text-muted-foreground">{description}</p>
          </div>
          <div className="flex flex-wrap items-center gap-2">
            <Button
              type="button"
              variant="outline"
              size="sm"
              className="gap-1.5"
              disabled={queryResult.isFetching}
              onClick={refresh}
            >
              <RefreshCw
                className={queryResult.isFetching ? "size-3.5 animate-spin" : "size-3.5"}
              />
              {t("common.refresh")}
            </Button>
            <Button size="sm" className="gap-1.5" asChild>
              <Link to={createPath()}>
                <Plus className="size-4" />
                {t("catalog.createBtn", { title })}
              </Link>
            </Button>
          </div>
        </div>

        {pageData && revisionMismatch && status ? (
          <Alert>
            <AlertTriangle className="size-4" />
            <AlertTitle>{t("catalog.revisionMismatchTitle")}</AlertTitle>
            <AlertDescription className="mono text-xs">
              {t("catalog.revisionMismatchDesc", {
                dbRev: status.revision,
                loadedRev: status.loadedRevision,
              })}
            </AlertDescription>
          </Alert>
        ) : null}

        {actionError ? (
          <Alert variant="destructive">
            <AlertTitle>{t("catalog.actionFailed")}</AlertTitle>
            <AlertDescription>{actionError}</AlertDescription>
          </Alert>
        ) : null}

        {queryResult.error && !pageData ? (
          <Alert variant="destructive">
            <AlertTitle>{t("catalog.loadFailed")}</AlertTitle>
            <AlertDescription>{catalogErrorMessage(queryResult.error)}</AlertDescription>
          </Alert>
        ) : (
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
        )}
      </Main>

      {(editId || isNew) && pageData ? (
        <CatalogDialog
          key={isNew ? `new:${resource}` : detailQuery}
          resource={resource}
          mode={isNew ? "create" : "edit"}
          query={detailQuery}
          defaultParentId={scopedParentId}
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
