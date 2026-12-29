import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { Link, useLocation, useSearchParams } from "react-router";
import type { ColumnDef, SortingState } from "@tanstack/react-table";
import {
  ArrowDown,
  ArrowUp,
  Ban,
  CheckCircle2,
  Code2,
  GripVertical,
  MoreVertical,
  Pencil,
  Plus,
  Trash2,
} from "lucide-react";
import { toast } from "sonner";
import { useAuth } from "@/context/auth-provider";
import { useRealtime } from "@/context/realtime-provider";
import { cn } from "@/lib/utils";
import {
  CatalogStatusBadge,
  ShortHashBadge,
  TagsCell,
} from "@/features/catalog/components/catalog-cells";
import {
  DataTable,
  DataTableColumnHeader,
  type DataTableFilterConfig,
} from "@/components/data-table";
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
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip";
import type { McpEditorTab } from "./mcp-editor-dialog";
import { McpRouteEditorDialog, type McpRouteListItem } from "./mcp-route-editor-dialog";
import { moveRoute } from "./route-order";

export function McpRoutesPage() {
  const { t } = useTranslation();
  const { csrfToken } = useAuth();
  const { onEvent } = useRealtime();
  const [searchParams, setSearchParams] = useSearchParams();
  const location = useLocation();
  const [items, setItems] = useState<McpRouteListItem[]>([]);
  const [loading, setLoading] = useState(true);
  const [busyId, setBusyId] = useState<string | null>(null);
  const [searchValue, setSearchValue] = useState("");
  const [statusFilter, setStatusFilter] = useState<string[]>([]);
  const [sorting, setSorting] = useState<SortingState>([]);
  const [revision, setRevision] = useState<number | null>(null);
  const [dragId, setDragId] = useState<string | null>(null);
  const [dropId, setDropId] = useState<string | null>(null);
  const loadSequence = useRef(0);

  const [editorState, setEditorState] = useState<
    | { mode: "create" }
    | { mode: "edit"; routeId: string; initialTab: McpEditorTab }
    | null
  >(null);

  const urlEditId = searchParams.get("edit");
  const urlTab: McpEditorTab = searchParams.get("tab") === "scripts" ? "scripts" : "properties";
  const urlScriptId = searchParams.get("script") ?? undefined;
  const activeEditor =
    editorState ??
    (urlEditId ? { mode: "edit" as const, routeId: urlEditId, initialTab: urlTab } : null);

  const load = useCallback(async () => {
    const sequence = ++loadSequence.current;
    setLoading(true);
    setRevision(null);
    try {
      const all: McpRouteListItem[] = [];
      let revision: number | null = null;
      let page = 1;
      let hasNext: boolean;
      do {
        const res = await fetch(`/api/v1/mcp/routes?page=${page}&pageSize=100`, {
          credentials: "same-origin",
        });
        if (!res.ok) throw new Error("Failed to load MCP routes");
        const result = (await res.json()) as {
          items: McpRouteListItem[];
          revision: number;
          hasNext: boolean;
        };
        if (revision !== null && result.revision !== revision) {
          throw new Error("Catalog changed while loading MCP routes");
        }
        revision = result.revision;
        all.push(...result.items);
        hasNext = result.hasNext;
        page += 1;
      } while (hasNext);
      if (sequence === loadSequence.current) {
        setItems(all);
        setRevision(revision);
      }
    } catch {
      if (sequence === loadSequence.current) toast.error(t("mcpGateway.routes.toastLoadErr"));
    } finally {
      if (sequence === loadSequence.current) setLoading(false);
    }
  }, [t]);
  useEffect(() => {
    void load();
  }, [load]);

  useEffect(
    () =>
      onEvent("catalog.changed", () => {
        void load();
      }),
    [load, onEvent],
  );

  const reorder = useCallback(
    async (fromId: string, toId: string) => {
      const nextOrder = moveRoute(items, fromId, toId);
      if (!nextOrder || revision === null || busyId !== null) return;
      setBusyId(fromId);
      try {
        const res = await fetch("/api/v1/mcp/routes/reorder", {
          method: "POST",
          credentials: "same-origin",
          headers: {
            "content-type": "application/json",
            "x-csrf-token": csrfToken,
          },
          body: JSON.stringify({ ids: nextOrder.map((route) => route.id), expectedRevision: revision }),
        });
        if (!res.ok) throw new Error("Failed to reorder MCP routes");
      } catch {
        toast.error(t("mcpGateway.routes.toastReorderErr"));
      } finally {
        await load();
        setBusyId(null);
      }
    },
    [busyId, csrfToken, items, load, revision, t],
  );

  const handleMove = useCallback(
    (item: McpRouteListItem, delta: -1 | 1) => {
      const idx = items.findIndex((route) => route.id === item.id);
      const target = items[idx + delta];
      if (idx >= 0 && target) void reorder(item.id, target.id);
    },
    [items, reorder],
  );
  const handleToggleEnabled = useCallback(
    async (item: McpRouteListItem) => {
      setBusyId(item.id);
      try {
        const res = await fetch("/api/v1/mcp/routes", {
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
          }),
        });
        if (!res.ok) {
          toast.error(t("mcpGateway.routes.toastStateErr"));
          return;
        }
        toast.success(
          !item.enabled
            ? t("mcpGateway.routes.toastEnabled")
            : t("mcpGateway.routes.toastDisabled"),
        );
        void load();
      } finally {
        setBusyId(null);
      }
    },
    [csrfToken, load, t],
  );

  const handleDelete = useCallback(
    async (item: McpRouteListItem) => {
      setBusyId(item.id);
      try {
        const res = await fetch(`/api/v1/mcp/routes?id=${encodeURIComponent(item.id)}`, {
          method: "DELETE",
          credentials: "same-origin",
          headers: { "x-csrf-token": csrfToken },
        });
        if (!res.ok) {
          toast.error(t("mcpGateway.routes.toastDeleteErr"));
          return;
        }
        toast.success(t("mcpGateway.routes.toastDeleted", { name: item.name }));
        void load();
      } finally {
        setBusyId(null);
      }
    },
    [csrfToken, load, t],
  );

  const filteredItems = useMemo(() => {
    const q = searchValue.trim().toLowerCase();
    return items.filter((item) => {
      if (q) {
        const hay = `${item.name} ${item.slug} ${item.id} ${(item.derivedTags ?? []).join(" ")} ${(item.derivedBindings ?? []).map((b) => `${b.endpoints.join(" ")} ${b.server}`).join(" ")}`.toLowerCase();
        if (!hay.includes(q)) return false;
      }
      if (statusFilter.length > 0) {
        const key = item.enabled ? "enabled" : "disabled";
        if (!statusFilter.includes(key)) return false;
      }
      return true;
    });
  }, [items, searchValue, statusFilter]);

  const isFiltered = Boolean(searchValue.trim()) || statusFilter.length > 0;
  const canReorder = !isFiltered && sorting.length === 0 && items.length > 1 && revision !== null && !loading && busyId === null;

  const filters: DataTableFilterConfig[] = useMemo(
    () => [
      {
        columnId: "enabled",
        title: t("common.status"),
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

  const columns: ColumnDef<McpRouteListItem>[] = useMemo(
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
            aria-label={t("table.selectAll")}
            className="translate-y-[2px]"
          />
        ),
        cell: ({ row }) => (
          <Checkbox
            checked={row.getIsSelected()}
            onCheckedChange={(value) => {
              row.toggleSelected(!!value);
            }}
            aria-label={t("table.selectRow")}
            className="translate-y-[2px]"
          />
        ),
      },
      {
        id: "shortHash",
        accessorKey: "id",
        meta: { label: t("catalog.columns.id") },
        header: ({ column }) => (
          <DataTableColumnHeader column={column} title={t("catalog.columns.id")} />
        ),
        cell: ({ row }) => <ShortHashBadge id={row.original.id} />,
      },
      {
        id: "entity",
        accessorFn: (row) => `${row.name} ${row.slug} ${row.id}`,
        meta: { label: t("mcpGateway.routes.colRoute") },
        header: ({ column }) => (
          <DataTableColumnHeader column={column} title={t("mcpGateway.routes.colRoute")} />
        ),
        cell: ({ row }) => {
          const item = row.original;
          return (
            <Button
              variant="ghost"
              size="sm"
              className="-ms-2 h-auto min-w-0 max-w-full justify-start px-2 py-1 text-start font-normal hover:bg-muted/80"
              asChild
          >
                <Link
                  state={listStateFor(location.search)}
                  to={`/mcp-routes/${encodeURIComponent(item.id)}`}
                >
                  <EntityDisplay
                id={item.id}
                slug={item.slug}
                name={item.name}
                icon={item.icon || "mcp"}
                subtitle={item.slug}
                size={20}
                  />
                </Link>
            </Button>
          );
        },
      },
      {
        id: "position",
        accessorKey: "position",
        meta: { label: t("catalog.columns.position") },
        header: ({ column }) => (
          <DataTableColumnHeader column={column} title={t("catalog.columns.position")} />
        ),
        cell: ({ row }) => (
          <div className="flex items-center gap-1.5">
            {canReorder ? (
              <span className="cursor-grab text-muted-foreground active:cursor-grabbing" title={t("catalog.dragToReorder")}>
                <GripVertical className="size-3.5" />
              </span>
            ) : null}
            <span className="mono text-xs">{row.original.position ?? "—"}</span>
          </div>
        ),
      },
      {
        id: "status",
        accessorKey: "enabled",
        meta: { label: t("common.status") },
        header: ({ column }) => (
          <DataTableColumnHeader column={column} title={t("common.status")} />
        ),
        cell: ({ row }) => <CatalogStatusBadge enabled={row.original.enabled} />,
      },
      {
        id: "scriptCount",
        accessorKey: "scriptCount",
        meta: { label: t("mcpGateway.endpoints.colScripts") },
        header: ({ column }) => (
          <DataTableColumnHeader column={column} title={t("mcpGateway.endpoints.colScripts")} />
        ),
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
                  routeId: item.id,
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
        header: () => <span className="sr-only">{t("common.actions")}</span>,
        cell: ({ row }) => {
          const item = row.original;
          const idx = items.findIndex((r) => r.id === item.id);
          return (
            <div className="flex justify-end">
              <DropdownMenu>
                <DropdownMenuTrigger asChild>
                  <Button
                    variant="ghost"
                    size="icon"
                    className="size-8"
                    disabled={busyId === item.id}
                    aria-label={t("common.actions")}
                  >
                    <MoreVertical className="size-4" />
                  </Button>
                </DropdownMenuTrigger>
                <DropdownMenuContent align="end" className="w-44">
                  <DropdownMenuItem
                    onClick={() => {
                      setEditorState({
                        mode: "edit",
                        routeId: item.id,
                        initialTab: "properties",
                      });
                    }}
                  >
                    <Pencil className="size-4" />
                    <span>{t("common.edit")}</span>
                  </DropdownMenuItem>
                  <DropdownMenuItem
                    onClick={() => {
                      setEditorState({
                        mode: "edit",
                        routeId: item.id,
                        initialTab: "scripts",
                      });
                    }}
                  >
                    <Code2 className="size-4" />
                    <span>{t("catalog.columns.scripts")}</span>
                  </DropdownMenuItem>
                  {canReorder ? (
                    <>
                      <DropdownMenuSeparator />
                      <DropdownMenuItem
                        disabled={idx <= 0}
                        onClick={() => { handleMove(item, -1); }}
                      >
                        <ArrowUp className="size-4" />
                        <span>{t("catalog.moveUp", { name: item.name || item.id })}</span>
                      </DropdownMenuItem>
                      <DropdownMenuItem
                        disabled={idx < 0 || idx >= items.length - 1}
                        onClick={() => { handleMove(item, 1); }}
                      >
                        <ArrowDown className="size-4" />
                        <span>{t("catalog.moveDown", { name: item.name || item.id })}</span>
                      </DropdownMenuItem>
                    </>
                  ) : null}
                  <DropdownMenuSeparator />
                  <DropdownMenuItem onClick={() => void handleToggleEnabled(item)}>
                    {item.enabled ? <Ban className="size-4" /> : <CheckCircle2 className="size-4" />}
                    <span>{item.enabled ? t("common.disable") : t("common.enable")}</span>
                  </DropdownMenuItem>
                  <DropdownMenuSeparator />
                  <DropdownMenuItem
                    variant="destructive"
                    onClick={() => void handleDelete(item)}
                  >
                    <Trash2 className="size-4" />
                    <span>{t("common.delete")}</span>
                  </DropdownMenuItem>
                </DropdownMenuContent>
              </DropdownMenu>
            </div>
          );
        },
      },
    ],
    [busyId, canReorder, handleDelete, handleMove, handleToggleEnabled, items, location.search, t],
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
            <h1 className="text-2xl font-bold tracking-tight">{t("mcpGateway.routes.title")}</h1>
            <p className="text-sm text-muted-foreground">{t("mcpGateway.routes.subtitle")}</p>
          </div>
          <Button
            size="sm"
            onClick={() => {
              setEditorState({ mode: "create" });
            }}
          >
            <Plus className="size-4" />
            {t("mcpGateway.routes.newBtn")}
          </Button>
        </div>

        <DataTable
          columns={columns}
          data={filteredItems}
          isLoading={loading && items.length === 0}
          isFetching={loading && items.length > 0}
          searchValue={searchValue}
          onSearchChange={setSearchValue}
          searchPlaceholder={t("mcpGateway.routes.searchPlaceholder")}
          filters={filters}
          isFiltered={isFiltered}
          onResetFilters={() => {
            setSearchValue("");
            setStatusFilter([]);
          }}
          emptyMessage={t("mcpGateway.routes.empty")}
          sorting={sorting}
          onSortingChange={setSorting}
          enableRowSelection
          getRowId={(row) => row.id}
          getRowProps={canReorder ? (row) => ({
            draggable: true,
            onDragStart: (event) => {
              event.dataTransfer.effectAllowed = "move";
              setDragId(row.original.id);
            },
            onDragOver: (event) => {
              event.preventDefault();
              setDropId(row.original.id);
            },
            onDrop: (event) => {
              event.preventDefault();
              if (dragId && dragId !== row.original.id) void reorder(dragId, row.original.id);
              setDragId(null);
              setDropId(null);
            },
            onDragEnd: () => {
              setDragId(null);
              setDropId(null);
            },
            className: cn(
              dragId === row.original.id && "opacity-50",
              dropId === row.original.id && dragId !== row.original.id && "border-t-2 border-t-primary bg-primary/5",
            ),
          }) : undefined}
          pageSizeOptions={[12, 25, 50, 100]}
          initialPageSize={25}
        />
      </Main>

      {activeEditor ? (
        <McpRouteEditorDialog
          mode={activeEditor.mode}
          routeId={activeEditor.mode === "edit" ? activeEditor.routeId : undefined}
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
