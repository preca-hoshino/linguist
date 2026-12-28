import { useCallback, useEffect, useMemo, useState } from "react";
import { useTranslation } from "react-i18next";
import { Link, useLocation, useSearchParams } from "react-router";
import type { ColumnDef, SortingState } from "@tanstack/react-table";
import {
  Ban,
  CheckCircle2,
  Code2,
  Copy,
  GitCompareArrows,
  Lock,
  MoreVertical,
  Pencil,
  Plus,
  RotateCw,
  Trash2,
} from "lucide-react";
import { toast } from "sonner";
import { useAuth } from "@/context/auth-provider";
import { useRealtime } from "@/context/realtime-provider";
import {
  CatalogStatusBadge,
  ShortHashBadge,
  TagsCell,
} from "@/features/catalog/components/catalog-cells";
import {
  HealthBar,
  HistoryContext,
  RangeSelect,
  useHealthHistory,
} from "@/features/catalog/components/health-history";
import {
  DataTable,
  DataTableColumnHeader,
  type DataTableFilterConfig,
} from "@/components/data-table";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip";
import { EntityDisplay } from "@/components/entity-display";
import { listStateFor } from "@/components/detail-page/use-detail-back";
import { GithubLink } from "@/components/github-link";
import { LanguageSwitch } from "@/components/language-switch";
import { Header } from "@/components/layout/header";
import { Main } from "@/components/layout/main";
import { ProfileDropdown } from "@/components/profile-dropdown";
import { QuickConnectButton } from "@/components/quick-connect/quick-connect-button";
import { RealtimeStatusBadge } from "@/components/realtime-status-badge";
import { Search } from "@/components/search";
import { ThemeSwitch } from "@/components/theme-switch";
import { Button } from "@/components/ui/button";
import { Checkbox } from "@/components/ui/checkbox";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import {
  McpEndpointEditorDialog,
  type McpEditorTab,
  type McpEndpointListItem,
} from "./mcp-editor-dialog";

export function McpEndpointsPage() {
  const { t } = useTranslation();
  const { csrfToken } = useAuth();
  const { onEvent } = useRealtime();
  const [searchParams, setSearchParams] = useSearchParams();
  const location = useLocation();
  const [items, setItems] = useState<McpEndpointListItem[]>([]);
  const [revision, setRevision] = useState<number>(0);
  const [loading, setLoading] = useState(true);
  const [busyId, setBusyId] = useState<string | null>(null);
  const [searchValue, setSearchValue] = useState("");
  const [statusFilter, setStatusFilter] = useState<string[]>([]);
  const [sorting, setSorting] = useState<SortingState>([]);

  const [editorState, setEditorState] = useState<
    | { mode: "create" }
    | { mode: "edit"; endpointId: string; initialTab: McpEditorTab }
    | null
  >(null);

  const urlEditId = searchParams.get("edit");
  const urlTab: McpEditorTab = searchParams.get("tab") === "scripts" ? "scripts" : "properties";
  const urlScriptId = searchParams.get("script") ?? undefined;
  const activeEditor =
    editorState ??
    (urlEditId ? { mode: "edit" as const, endpointId: urlEditId, initialTab: urlTab } : null);

  const origin =
    typeof window !== "undefined" ? window.location.origin : "http://127.0.0.1:9527";

  const load = useCallback(async () => {
    setLoading(true);
    try {
      const epRes = await fetch("/api/v1/mcp/endpoints?page=1&pageSize=100", {
        credentials: "same-origin",
      });
      if (epRes.ok) {
        const d = (await epRes.json()) as { items: McpEndpointListItem[]; revision?: number };
        setItems(d.items);
        if (typeof d.revision === "number") setRevision(d.revision);
      }
    } finally {
      setLoading(false);
    }
  }, []);

  useEffect(() => {
    void load();
  }, [load]);

  useEffect(() => onEvent("catalog.changed", () => {
    void load();
  }), [load, onEvent]);

  const handleToggleEnabled = useCallback(
    async (item: McpEndpointListItem) => {
      setBusyId(item.id);
      try {
        const detailRes = await fetch(
          `/api/v1/mcp/endpoints/detail?id=${encodeURIComponent(item.id)}`,
          { credentials: "same-origin" },
        );
        if (!detailRes.ok) {
          toast.error(t("mcpGateway.endpoints.toastLoadErr"));
          return;
        }
        const detail = (await detailRes.json()) as {
          item: {
            id: string;
            slug: string;
            name: string;
            icon: string;
            allowQueryToken: boolean;
          };
        };
        const res = await fetch("/api/v1/mcp/endpoints", {
          method: "PUT",
          credentials: "same-origin",
          headers: {
            "content-type": "application/json",
            "x-csrf-token": csrfToken,
          },
          body: JSON.stringify({
            id: detail.item.id,
            slug: detail.item.slug,
            name: detail.item.name,
            icon: detail.item.icon,
            enabled: !item.enabled,
            allowQueryToken: detail.item.allowQueryToken,
          }),
        });
        if (!res.ok) {
          toast.error(t("mcpGateway.endpoints.toastStateErr"));
          return;
        }
        toast.success(!item.enabled ? t("mcpGateway.endpoints.toastEnabled") : t("mcpGateway.endpoints.toastDisabled"));
        void load();
      } finally {
        setBusyId(null);
      }
    },
    [csrfToken, load, t],
  );

  const handleRotateKey = useCallback(
    async (id: string) => {
      setBusyId(id);
      try {
        const res = await fetch(`/api/v1/mcp/endpoints/${encodeURIComponent(id)}/rotate-key`, {
          method: "POST",
          credentials: "same-origin",
          headers: { "x-csrf-token": csrfToken },
        });
        if (!res.ok) {
          toast.error(t("mcpGateway.endpoints.toastRotateErr"));
          return;
        }
        toast.success(t("mcpGateway.endpoints.toastRotated"));
      } finally {
        setBusyId(null);
      }
    },
    [csrfToken, t],
  );

  const handleDelete = useCallback(
    async (item: McpEndpointListItem) => {
      setBusyId(item.id);
      try {
        const res = await fetch(`/api/v1/mcp/endpoints?id=${encodeURIComponent(item.id)}`, {
          method: "DELETE",
          credentials: "same-origin",
          headers: { "x-csrf-token": csrfToken },
        });
        if (!res.ok) {
          toast.error(t("mcpGateway.endpoints.toastDeleteErr"));
          return;
        }
        toast.success(t("mcpGateway.endpoints.toastDeleted", { name: item.name }));
        void load();
      } finally {
        setBusyId(null);
      }
    },
    [csrfToken, load, t],
  );

  const history = useHealthHistory(
    "mcp-endpoints",
    items.map((item) => item.id).join(","),
    revision,
  );

  const filteredItems = useMemo(() => {
    const q = searchValue.trim().toLowerCase();
    return items.filter((item) => {
      if (q) {
        const tagsStr = (item.derivedTags ?? []).join(" ");
        const hay = `${item.id} ${item.name} ${item.slug} ${tagsStr}`.toLowerCase();
        if (!hay.includes(q)) return false;
      }
      if (statusFilter.length > 0) {
        const st = item.enabled ? "enabled" : "disabled";
        if (!statusFilter.includes(st)) return false;
      }
      return true;
    });
  }, [items, searchValue, statusFilter]);

  const filters = useMemo<ReadonlyArray<DataTableFilterConfig>>(
    () => [
      {
        columnId: "enabled",
        title: t("mcpGateway.common.status"),
        singleSelect: true,
        value: statusFilter,
        onChange: setStatusFilter,
        options: [
          { label: t("common.enabled"), value: "enabled" },
          { label: t("common.disabled"), value: "disabled" },
        ],
      },
    ],
    [statusFilter, t],
  );

  const isFiltered = searchValue.trim().length > 0 || statusFilter.length > 0;

  const columns = useMemo<ColumnDef<McpEndpointListItem>[]>(
    () => [
      {
        id: "select",
        enableSorting: false,
        enableHiding: false,
        header: ({ table }) => (
          <Checkbox
            checked={
              table.getIsAllPageRowsSelected() ||
              (table.getIsSomePageRowsSelected() && "indeterminate")
            }
            onCheckedChange={(value) => {
              table.toggleAllPageRowsSelected(!!value);
            }}
            aria-label={t("mcpGateway.common.selectAll")}
            className="translate-y-[2px]"
          />
        ),
        cell: ({ row }) => (
          <Checkbox
            checked={row.getIsSelected()}
            onCheckedChange={(value) => {
              row.toggleSelected(!!value);
            }}
            aria-label={t("mcpGateway.common.selectRow")}
            className="translate-y-[2px]"
          />
        ),
      },
      {
        id: "shortHash",
        accessorKey: "id",
        meta: { label: "ID" },
        header: ({ column }) => <DataTableColumnHeader column={column} title="ID" />,
        cell: ({ row }) => <ShortHashBadge id={row.original.id} />,
      },
      {
        id: "entity",
        accessorFn: (row) => `${row.name} ${row.slug} ${row.id}`,
        meta: { label: t("mcpGateway.endpoints.colEndpoint") },
        header: ({ column }) => <DataTableColumnHeader column={column} title={t("mcpGateway.endpoints.colEndpoint")} />,
        cell: ({ row }) => {
          const ep = row.original;
          return (
            <Button
              variant="ghost"
              size="sm"
              className="-ms-2 h-auto max-w-64 justify-start gap-2.5 px-2 py-1 text-start font-normal hover:bg-muted/80"
              asChild
          >
                <Link
                  state={listStateFor(location.search)}
                  to={`/mcp-endpoints/${encodeURIComponent(ep.id)}`}
                >
                  <EntityDisplay
                id={ep.id}
                slug={ep.slug}
                name={ep.name}
                icon={ep.icon}
                subtitle={ep.slug || ep.id}
                size={24}
                  />
                </Link>
            </Button>
          );
        },
      },
      {
        id: "enabled",
        accessorKey: "enabled",
        meta: { label: t("mcpGateway.common.status") },
        header: ({ column }) => <DataTableColumnHeader column={column} title={t("mcpGateway.common.status")} />,
        cell: ({ row }) => <CatalogStatusBadge enabled={row.original.enabled} />,
      },
      {
        id: "reliability",
        enableSorting: false,
        meta: { label: t("catalog.columns.monitoring") },
        header: () => t("catalog.columns.monitoring"),
        cell: ({ row }) => <HealthBar id={row.original.id} />,
      },
      {
        id: "endpointUrl",
        accessorKey: "slug",
        meta: { label: t("mcpGateway.endpoints.colUrl") },
        header: () => t("mcpGateway.endpoints.colUrl"),
        cell: ({ row }) => {
          const fullUrl = `${origin}/mcp/${row.original.slug}`;
          return (
            <button
              type="button"
              className="group mono inline-flex max-w-64 items-center gap-1.5 rounded-md px-1.5 py-1 text-xs text-muted-foreground transition-colors hover:bg-muted/80 hover:text-foreground"
              title={t("mcpGateway.endpoints.clickCopyUrl")}
              onClick={(e) => {
                e.stopPropagation();
                void navigator.clipboard.writeText(fullUrl);
                toast.success(t("mcpGateway.endpoints.copiedUrl"));
              }}
            >
              <span className="truncate">{fullUrl}</span>
              <Copy className="size-3 shrink-0 opacity-0 transition-opacity group-hover:opacity-70" />
            </button>
          );
        },
      },
      {
        id: "bindingCount",
        accessorKey: "bindingCount",
        meta: { label: t("mcpGateway.endpoints.colBindings") },
        header: ({ column }) => <DataTableColumnHeader column={column} title={t("mcpGateway.endpoints.colBindings")} />,
        cell: ({ row }) => {
          const ep = row.original;
          if (ep.isSystem) {
            return (
              <Button
                variant="ghost"
                size="sm"
                className="-ms-2 h-7 gap-1.5 px-2 text-xs font-medium text-emerald-600 hover:bg-muted/80 dark:text-emerald-400"
                asChild
              >
                <Link to="/settings/mcp">
                  <Lock className="size-3.5" />
                  <span>{t("mcpGateway.endpoints.builtinDirectLabel")}</span>
                </Link>
              </Button>
            );
          }
          return (
            <Button
              variant="ghost"
              size="sm"
              className="-ms-2 h-7 gap-1.5 px-2 text-xs font-medium text-primary hover:bg-muted/80"
              asChild
            >
              <Link to="/mcp-routes">
                <GitCompareArrows className="size-3.5" />
                <span className="mono tabular-nums">
                  {t("mcpGateway.common.bindingsCount", { count: ep.bindingCount })}
                </span>
              </Link>
            </Button>
          );
        },
      },
      {
        id: "scriptCount",
        accessorKey: "scriptCount",
        meta: { label: t("mcpGateway.endpoints.colScripts") },
        header: ({ column }) => <DataTableColumnHeader column={column} title={t("mcpGateway.endpoints.colScripts")} />,
        cell: ({ row }) => {
          const item = row.original;
          if (item.isSystem) {
            return <span className="text-xs text-muted-foreground">—</span>;
          }
          const summary = item.scriptsSummary ?? [];
          const hooks = item.derivedHooks ?? [];
          const trigger = (
            <Button
              variant="ghost"
              size="sm"
              className="-ms-2 h-7 gap-1.5 px-2 text-xs font-medium text-primary hover:bg-muted/80"
              onClick={() => {
                setEditorState({
                  mode: "edit",
                  endpointId: item.id,
                  initialTab: "scripts",
                });
              }}
            >
              <Code2 className="size-3.5" />
              <span>{t("mcpGateway.common.scriptsCount", { count: item.scriptCount })}</span>
            </Button>
          );
          if (item.scriptCount === 0 || (summary.length === 0 && hooks.length === 0)) {
            return trigger;
          }
          return (
            <Tooltip>
              <TooltipTrigger asChild>{trigger}</TooltipTrigger>
              <TooltipContent side="top" className="max-w-xs space-y-1 text-xs">
                {summary.map((s) => (
                  <div key={s.id} className="flex items-center justify-between gap-3">
                    <span className="truncate font-medium">{s.name || s.slug}</span>
                    <span className="mono text-[11px] opacity-80">
                      {s.id} · {s.enabled ? t("common.enabled") : t("common.disabled")}
                    </span>
                  </div>
                ))}
                {hooks.length > 0 ? (
                  <div className="mono border-t border-border/40 pt-1 text-[11px] opacity-80">
                    {hooks.join(", ")}
                  </div>
                ) : null}
              </TooltipContent>
            </Tooltip>
          );
        },
      },
      {
        id: "tags",
        accessorFn: (row) => (row.derivedTags ?? []).join(","),
        meta: { label: t("catalog.columns.tags") },
        header: () => t("catalog.columns.tags"),
        cell: ({ row }) => <TagsCell tags={row.original.derivedTags ?? []} />,
      },
      {
        id: "actions",
        enableSorting: false,
        enableHiding: false,
        header: () => <span className="sr-only">{t("mcpGateway.common.actions")}</span>,
        cell: ({ row }) => {
          const ep = row.original;
          const isRowBusy = busyId === ep.id;
          return (
            <div className="flex justify-end">
              <DropdownMenu modal={false}>
                <DropdownMenuTrigger asChild>
                  <Button
                    type="button"
                    variant="ghost"
                    size="icon"
                    className="size-8"
                    disabled={isRowBusy}
                    aria-label={t("mcpGateway.common.actions")}
                  >
                    <MoreVertical className="size-4" />
                  </Button>
                </DropdownMenuTrigger>
                <DropdownMenuContent align="end" className="w-40">
                  <DropdownMenuItem
                    onSelect={() => { setEditorState({ mode: "edit", endpointId: ep.id, initialTab: "properties" }); }
                    }
                  >
                    <Pencil className="size-4" />
                    <span>{t("catalog.actions.edit")}</span>
                  </DropdownMenuItem>
                  <DropdownMenuItem
                    onSelect={() => {
                      void navigator.clipboard.writeText(`${origin}/mcp/${ep.slug}`);
                      toast.success(t("mcpGateway.endpoints.copiedUrl"));
                    }}
                  >
                    <Copy className="size-4" />
                    <span>{t("mcpGateway.endpoints.actionCopyUrl")}</span>
                  </DropdownMenuItem>
                  <DropdownMenuItem onSelect={() => void handleRotateKey(ep.id)}>
                    <RotateCw className="size-4" />
                    <span>{t("mcpGateway.endpoints.actionRotateKey")}</span>
                  </DropdownMenuItem>
                  <DropdownMenuItem onSelect={() => void handleToggleEnabled(ep)}>
                    {ep.enabled ? (
                      <>
                        <Ban className="size-4 text-amber-600 dark:text-amber-400" />
                        <span>{t("catalog.actions.disable")}</span>
                      </>
                    ) : (
                      <>
                        <CheckCircle2 className="size-4 text-emerald-600 dark:text-emerald-400" />
                        <span>{t("catalog.actions.enable")}</span>
                      </>
                    )}
                  </DropdownMenuItem>
                  {!ep.isSystem ? (
                    <>
                      <DropdownMenuSeparator />
                      <DropdownMenuItem
                        variant="destructive"
                        onSelect={() => void handleDelete(ep)}
                      >
                        <Trash2 className="size-4" />
                        <span>{t("catalog.actions.delete")}</span>
                      </DropdownMenuItem>
                    </>
                  ) : null}
                </DropdownMenuContent>
              </DropdownMenu>
            </div>
          );
        },
      },
    ],
    [busyId, handleDelete, handleRotateKey, handleToggleEnabled, location.search, origin, t],
  );

  return (
    <>
      <Header fixed>
        <Search className="me-auto min-w-0" />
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
            <h1 className="text-2xl font-bold tracking-tight">{t("mcpGateway.endpoints.title")}</h1>
            <p className="text-sm text-muted-foreground">
              {t("mcpGateway.endpoints.subtitle")}
            </p>
          </div>
          <div className="flex items-center gap-2">
            <RangeSelect history={history} />
            <Button size="sm" onClick={() => { setEditorState({ mode: "create" }); }}>
              <Plus className="size-4" />
              {t("mcpGateway.endpoints.newBtn")}
            </Button>
          </div>
        </div>

        <HistoryContext.Provider value={history}>
          <DataTable
            columns={columns}
            data={filteredItems}
            isLoading={loading && items.length === 0}
            isFetching={loading && items.length > 0}
            searchValue={searchValue}
            onSearchChange={setSearchValue}
            searchPlaceholder={t("mcpGateway.endpoints.searchPlaceholder")}
            filters={filters}
            isFiltered={isFiltered}
            onResetFilters={() => {
              setSearchValue("");
              setStatusFilter([]);
            }}
            emptyMessage={t("mcpGateway.endpoints.empty")}
            sorting={sorting}
            onSortingChange={setSorting}
            initialColumnVisibility={{ endpointUrl: false }}
            enableRowSelection
            getRowId={(row) => row.id}
            pageSizeOptions={[12, 25, 50, 100]}
            initialPageSize={25}
          />
        </HistoryContext.Provider>
      </Main>

      {activeEditor ? (
        <McpEndpointEditorDialog
          mode={activeEditor.mode}
          endpointId={activeEditor.mode === "edit" ? activeEditor.endpointId : undefined}
          initialTab={activeEditor.mode === "edit" ? activeEditor.initialTab : "properties"}
          initialScriptId={activeEditor.mode === "edit" && !editorState ? urlScriptId : undefined}
          onSaved={() => void load()}
          onClose={() => {
            setEditorState(null);
            if (urlEditId) {
              const next = new URLSearchParams(searchParams);
              next.delete("edit");
              next.delete("tab");
              next.delete("script");
              setSearchParams(next, { replace: true });
            }
          }}
        />
      ) : null}
    </>
  );
}
