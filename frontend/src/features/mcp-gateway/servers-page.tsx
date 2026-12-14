import { useCallback, useEffect, useMemo, useState } from "react";
import { useTranslation } from "react-i18next";
import { useSearchParams } from "react-router";
import type { ColumnDef, SortingState } from "@tanstack/react-table";
import {
  Ban,
  CheckCircle2,
  Code2,
  Copy,
  Globe,
  KeyRound,
  Lock,
  MoreVertical,
  Pencil,
  Plus,
  Radio,
  RefreshCw,
  Terminal,
  Trash2,
  Wrench,
} from "lucide-react";
import { cn } from "@/lib/utils";
import { toast } from "sonner";
import { useAuth } from "@/context/auth-provider";
import { useRealtime } from "@/context/realtime-provider";
import {
  ShortHashBadge,
  TagsCell,
} from "@/features/catalog/components/catalog-cells";
import {
  CircuitBadge,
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
import { GithubLink } from "@/components/github-link";
import { LanguageSwitch } from "@/components/language-switch";
import { Header } from "@/components/layout/header";
import { Main } from "@/components/layout/main";
import { ProfileDropdown } from "@/components/profile-dropdown";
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
  McpServerEditorDialog,
  type McpEditorTab,
  type McpServerListItem,
} from "./mcp-editor-dialog";

function transportLabel(t: McpServerListItem["transportType"]): string {
  switch (t) {
    case "streamable_http":
      return "Streamable HTTP";
    case "sse":
      return "Legacy SSE";
    case "stdio":
      return "Stdio";
    case "builtin":
      return "Builtin";
  }
}

function TransportIcon({
  type,
  isSystem,
}: {
  type: McpServerListItem["transportType"];
  isSystem: boolean;
}) {
  switch (type) {
    case "streamable_http":
      return <Globe className="size-4 shrink-0 text-muted-foreground" />;
    case "sse":
      return <Radio className="size-4 shrink-0 text-muted-foreground" />;
    case "stdio":
      return <Terminal className="size-4 shrink-0 text-muted-foreground" />;
    case "builtin":
      return (
        <Lock
          className={cn(
            "size-4 shrink-0",
            isSystem ? "text-emerald-600 dark:text-emerald-400" : "text-muted-foreground",
          )}
        />
      );
  }
}

function transportTarget(item: McpServerListItem): string {
  if (item.transportType === "builtin") return "linguist://admin-mcp";
  if (item.transportType === "stdio") {
    const cmd = typeof item.transportConfig.command === "string" ? item.transportConfig.command : "";
    const args = Array.isArray(item.transportConfig.args)
      ? item.transportConfig.args.filter((v): v is string | number | boolean => typeof v !== "object").map(String).join(" ")
      : "";
    return `${cmd} ${args}`.trim() || "stdio";
  }
  const rawUrl = item.transportConfig.url ?? item.transportConfig.sseUrl;
  return typeof rawUrl === "string" ? rawUrl : "";
}

export function McpServersPage() {
  const { t } = useTranslation();
  const { csrfToken } = useAuth();
  const { onEvent } = useRealtime();
  const [searchParams, setSearchParams] = useSearchParams();
  const [items, setItems] = useState<McpServerListItem[]>([]);
  const [revision, setRevision] = useState<number>(0);
  const [loading, setLoading] = useState(true);
  const [busyId, setBusyId] = useState<string | null>(null);
  const [searchValue, setSearchValue] = useState("");
  const [transportFilter, setTransportFilter] = useState<string[]>([]);
  const [statusFilter, setStatusFilter] = useState<string[]>([]);
  const [sorting, setSorting] = useState<SortingState>([]);

  const [editorState, setEditorState] = useState<
    | { mode: "create" }
    | { mode: "edit"; serverId: string; initialTab: McpEditorTab; initialFocus?: "tools" }
    | null
  >(null);

  const urlEditId = searchParams.get("edit");
  const urlTab: McpEditorTab = searchParams.get("tab") === "scripts" ? "scripts" : "properties";
  const activeEditor =
    editorState ??
    (urlEditId
      ? { mode: "edit" as const, serverId: urlEditId, initialTab: urlTab, initialFocus: undefined }
      : null);

  const load = useCallback(async () => {
    setLoading(true);
    try {
      const res = await fetch("/api/v1/mcp/servers?page=1&pageSize=100", {
        credentials: "same-origin",
      });
      if (res.ok) {
        const data = (await res.json()) as { items: McpServerListItem[]; revision?: number };
        setItems(data.items);
        if (typeof data.revision === "number") setRevision(data.revision);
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
    async (item: McpServerListItem) => {
      setBusyId(item.id);
      try {
        const res = await fetch("/api/v1/mcp/servers", {
          method: "PUT",
          credentials: "same-origin",
          headers: {
            "content-type": "application/json",
            "x-csrf-token": csrfToken,
          },
          body: JSON.stringify({
            id: item.id,
            slug: item.slug,
            name: item.name,
            icon: item.icon,
            enabled: !item.enabled,
            transportType: item.transportType,
            transportConfig: item.transportConfig,
            healthEnabled: item.healthEnabled,
            healthMode: item.healthMode,
            healthToolName: item.healthToolName ?? null,
            healthToolArgs: item.healthToolArgs ?? null,
          }),
        });
        if (!res.ok) {
          toast.error(t("mcpGateway.servers.toastStateErr"));
          return;
        }
        toast.success(!item.enabled ? t("mcpGateway.servers.toastEnabled") : t("mcpGateway.servers.toastDisabled"));
        void load();
      } finally {
        setBusyId(null);
      }
    },
    [csrfToken, load, t],
  );

  const handleTest = useCallback(
    async (id: string) => {
      setBusyId(id);
      try {
        const res = await fetch(`/api/v1/mcp/servers/${encodeURIComponent(id)}/test`, {
          method: "POST",
          credentials: "same-origin",
          headers: { "x-csrf-token": csrfToken },
        });
        const data = (await res.json()) as { ok: boolean; toolCount?: number; error?: string };
        if (res.ok && data.ok) {
          toast.success(t("mcpGateway.servers.toastTestOk", { count: data.toolCount ?? 0 }));
          void load();
        } else {
          toast.error(data.error ?? t("mcpGateway.servers.toastTestFail"));
        }
      } finally {
        setBusyId(null);
      }
    },
    [csrfToken, load, t],
  );

  const handleDelete = useCallback(
    async (item: McpServerListItem) => {
      if (item.isSystem) return;
      setBusyId(item.id);
      try {
        const res = await fetch(`/api/v1/mcp/servers?id=${encodeURIComponent(item.id)}`, {
          method: "DELETE",
          credentials: "same-origin",
          headers: { "x-csrf-token": csrfToken },
        });
        if (!res.ok) {
          toast.error(t("mcpGateway.servers.toastDeleteErr"));
          return;
        }
        toast.success(t("mcpGateway.servers.toastDeleted", { name: item.name }));
        void load();
      } finally {
        setBusyId(null);
      }
    },
    [csrfToken, load, t],
  );

  const history = useHealthHistory(
    "mcp-servers",
    items.map((item) => item.id).join(","),
    revision,
  );

  const filteredItems = useMemo(() => {
    const q = searchValue.trim().toLowerCase();
    return items.filter((item) => {
      if (q) {
        const tagsStr = (item.derivedTags ?? []).join(" ");
        const hay = `${item.id} ${item.name} ${item.slug} ${transportTarget(item)} ${tagsStr}`.toLowerCase();
        if (!hay.includes(q)) return false;
      }
      if (transportFilter.length > 0 && !transportFilter.includes(item.transportType)) {
        return false;
      }
      if (statusFilter.length > 0) {
        const st = item.enabled ? "enabled" : "disabled";
        if (!statusFilter.includes(st)) return false;
      }
      return true;
    });
  }, [items, searchValue, transportFilter, statusFilter]);

  const filters = useMemo<ReadonlyArray<DataTableFilterConfig>>(
    () => [
      {
        columnId: "transportType",
        title: t("mcpGateway.servers.filterTransport"),
        value: transportFilter,
        onChange: setTransportFilter,
        options: [
          { label: "Streamable HTTP", value: "streamable_http" },
          { label: "Legacy SSE", value: "sse" },
          { label: "Stdio", value: "stdio" },
          { label: "Builtin", value: "builtin" },
        ],
      },
      {
        columnId: "enabled",
        title: t("mcpGateway.servers.filterStatus"),
        singleSelect: true,
        value: statusFilter,
        onChange: setStatusFilter,
        options: [
          { label: t("common.enabled"), value: "enabled" },
          { label: t("common.disabled"), value: "disabled" },
        ],
      },
    ],
    [transportFilter, statusFilter, t],
  );

  const isFiltered =
    searchValue.trim().length > 0 || transportFilter.length > 0 || statusFilter.length > 0;

  const columns = useMemo<ColumnDef<McpServerListItem>[]>(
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
        meta: { label: t("mcpGateway.servers.colServer") },
        header: ({ column }) => <DataTableColumnHeader column={column} title={t("mcpGateway.servers.colServer")} />,
        cell: ({ row }) => {
          const item = row.original;
          return (
            <Button
              variant="ghost"
              size="sm"
              className="-ms-2 h-auto max-w-64 justify-start gap-2.5 px-2 py-1 text-start font-normal hover:bg-muted/80"
              onClick={() => { setEditorState({ mode: "edit", serverId: item.id, initialTab: "properties" }); }}
            >
              <EntityDisplay
                id={item.id}
                slug={item.slug}
                name={item.name}
                icon={item.icon}
                subtitle={item.slug}
                size={24}
              />
            </Button>
          );
        },
      },
      {
        id: "enabled",
        accessorKey: "enabled",
        meta: { label: t("mcpGateway.common.status") },
        header: ({ column }) => <DataTableColumnHeader column={column} title={t("mcpGateway.common.status")} />,
        cell: ({ row }) => <CircuitBadge id={row.original.id} enabled={row.original.enabled} />,
      },
      {
        id: "reliability",
        enableSorting: false,
        meta: { label: t("catalog.columns.monitoring") },
        header: () => t("catalog.columns.monitoring"),
        cell: ({ row }) => <HealthBar id={row.original.id} />,
      },
      {
        id: "transportType",
        accessorKey: "transportType",
        meta: { label: t("mcpGateway.servers.colTransport") },
        header: ({ column }) => <DataTableColumnHeader column={column} title={t("mcpGateway.servers.colTransport")} />,
        cell: ({ row }) => {
          const item = row.original;
          const isBuiltinGreen = item.isSystem || item.transportType === "builtin";
          return (
            <div className="flex items-center gap-2">
              <span
                className={cn(
                  "inline-flex items-center gap-1.5 text-[13px] font-medium",
                  isBuiltinGreen ? "text-emerald-600 dark:text-emerald-400" : "text-foreground",
                )}
              >
                <TransportIcon type={item.transportType} isSystem={isBuiltinGreen} />
                <span>{transportLabel(item.transportType)}</span>
              </span>
              {item.hasCredentials ? (
                <KeyRound className="size-3.5 text-muted-foreground" aria-label={t("mcpGateway.common.credentialsEncrypted")} />
              ) : null}
            </div>
          );
        },
      },
      {
        id: "target",
        accessorFn: (row) => transportTarget(row),
        meta: { label: t("mcpGateway.servers.colTarget") },
        header: ({ column }) => <DataTableColumnHeader column={column} title={t("mcpGateway.servers.colTarget")} />,
        cell: ({ row }) => {
          const target = transportTarget(row.original);
          return (
            <button
              type="button"
              className="group mono -ms-1.5 inline-flex max-w-60 items-center gap-1.5 rounded-md px-1.5 py-1 text-xs text-muted-foreground transition-colors hover:bg-muted/80 hover:text-foreground"
              title={t("mcpGateway.servers.clickCopyTarget")}
              onClick={(e) => {
                e.stopPropagation();
                void navigator.clipboard.writeText(target);
                toast.success(t("mcpGateway.servers.copiedTarget"));
              }}
            >
              <span className="truncate">{target}</span>
              <Copy className="size-3 shrink-0 opacity-0 transition-opacity group-hover:opacity-70" />
            </button>
          );
        },
      },
      {
        id: "toolCount",
        accessorKey: "toolCount",
        meta: { label: t("mcpGateway.servers.colTools") },
        header: ({ column }) => <DataTableColumnHeader column={column} title={t("mcpGateway.servers.colTools")} />,
        cell: ({ row }) => (
          <Button
            variant="ghost"
            size="sm"
            className="-ms-2 h-7 gap-1.5 px-2 text-xs font-medium text-primary hover:bg-muted/80"
            onClick={() => {
              setEditorState({
                mode: "edit",
                serverId: row.original.id,
                initialTab: "properties",
                initialFocus: "tools",
              });
            }}
          >
            <Wrench className="size-3.5" />
            <span>{t("mcpGateway.common.toolsCount", { count: row.original.toolCount })}</span>
          </Button>
        ),
      },
      {
        id: "scriptCount",
        accessorKey: "scriptCount",
        meta: { label: t("mcpGateway.servers.colScripts") },
        header: ({ column }) => <DataTableColumnHeader column={column} title={t("mcpGateway.servers.colScripts")} />,
        cell: ({ row }) => {
          const item = row.original;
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
                  serverId: item.id,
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
          const item = row.original;
          const isRowBusy = busyId === item.id;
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
                    onSelect={() => { setEditorState({ mode: "edit", serverId: item.id, initialTab: "properties" }); }
                    }
                  >
                    <Pencil className="size-4" />
                    <span>{t("catalog.actions.edit")}</span>
                  </DropdownMenuItem>
                  <DropdownMenuItem onSelect={() => void handleTest(item.id)}>
                    <RefreshCw className="size-4" />
                    <span>{t("mcpGateway.servers.actionTestSync")}</span>
                  </DropdownMenuItem>
                  <DropdownMenuItem onSelect={() => void handleToggleEnabled(item)}>
                    {item.enabled ? (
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
                  {!item.isSystem ? (
                    <>
                      <DropdownMenuSeparator />
                      <DropdownMenuItem
                        variant="destructive"
                        onSelect={() => void handleDelete(item)}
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
    [busyId, handleDelete, handleTest, handleToggleEnabled, t],
  );

  return (
    <>
      <Header fixed>
        <Search className="me-auto min-w-0" />
        <div className="flex items-center gap-2">
          <RealtimeStatusBadge />
          <GithubLink />
          <LanguageSwitch />
          <ThemeSwitch />
          <ProfileDropdown />
        </div>
      </Header>

      <Main className="flex min-w-0 flex-1 flex-col gap-4 sm:gap-6">
        <div className="flex flex-wrap items-end justify-between gap-3">
          <div>
            <h1 className="text-2xl font-bold tracking-tight">{t("mcpGateway.servers.title")}</h1>
            <p className="text-sm text-muted-foreground">
              {t("mcpGateway.servers.subtitle")}
            </p>
          </div>
          <div className="flex items-center gap-2">
            <RangeSelect history={history} />
            <Button size="sm" onClick={() => { setEditorState({ mode: "create" }); }}>
              <Plus className="size-4" />
              {t("mcpGateway.servers.newBtn")}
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
            searchPlaceholder={t("mcpGateway.servers.searchPlaceholder")}
            filters={filters}
            isFiltered={isFiltered}
            onResetFilters={() => {
              setSearchValue("");
              setTransportFilter([]);
              setStatusFilter([]);
            }}
            emptyMessage={t("mcpGateway.servers.empty")}
            sorting={sorting}
            onSortingChange={setSorting}
            initialColumnVisibility={{ target: false }}
            enableRowSelection
            getRowId={(row) => row.id}
            pageSizeOptions={[12, 25, 50, 100]}
            initialPageSize={25}
          />
        </HistoryContext.Provider>
      </Main>

      {activeEditor ? (
        <McpServerEditorDialog
          mode={activeEditor.mode}
          serverId={activeEditor.mode === "edit" ? activeEditor.serverId : undefined}
          initialTab={activeEditor.mode === "edit" ? activeEditor.initialTab : "properties"}
          initialFocus={activeEditor.mode === "edit" ? activeEditor.initialFocus : undefined}
          onSaved={() => void load()}
          onClose={() => {
            setEditorState(null);
            if (urlEditId) {
              const next = new URLSearchParams(searchParams);
              next.delete("edit");
              next.delete("tab");
              setSearchParams(next, { replace: true });
            }
          }}
        />
      ) : null}
    </>
  );
}
