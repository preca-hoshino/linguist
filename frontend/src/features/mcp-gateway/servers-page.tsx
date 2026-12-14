import { useCallback, useEffect, useMemo, useState } from "react";
import { Link } from "react-router";
import type { ColumnDef, SortingState } from "@tanstack/react-table";
import {
  Ban,
  CheckCircle2,
  Code2,
  KeyRound,
  Lock,
  MoreVertical,
  Pencil,
  Play,
  Plus,
  RefreshCw,
  Settings2,
  Trash2,
  Wrench,
} from "lucide-react";
import { toast } from "sonner";
import { useAuth } from "@/context/auth-provider";
import {
  CatalogStatusBadge,
  ShortHashBadge,
} from "@/features/catalog/components/catalog-cells";
import {
  DataTable,
  DataTableColumnHeader,
  type DataTableFilterConfig,
} from "@/components/data-table";
import { EntityDisplay } from "@/components/entity-display";
import { GithubLink } from "@/components/github-link";
import { LanguageSwitch } from "@/components/language-switch";
import { Header } from "@/components/layout/header";
import { Main } from "@/components/layout/main";
import { ProfileDropdown } from "@/components/profile-dropdown";
import { RealtimeStatusBadge } from "@/components/realtime-status-badge";
import { Search } from "@/components/search";
import { ThemeSwitch } from "@/components/theme-switch";
import { Badge } from "@/components/ui/badge";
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
  const { csrfToken } = useAuth();
  const [items, setItems] = useState<McpServerListItem[]>([]);
  const [loading, setLoading] = useState(true);
  const [busyId, setBusyId] = useState<string | null>(null);
  const [searchValue, setSearchValue] = useState("");
  const [transportFilter, setTransportFilter] = useState<string[]>([]);
  const [statusFilter, setStatusFilter] = useState<string[]>([]);
  const [sorting, setSorting] = useState<SortingState>([]);

  const [editorState, setEditorState] = useState<
    | { mode: "create" }
    | { mode: "edit"; serverId: string; initialTab: McpEditorTab }
    | null
  >(null);

  const load = useCallback(async () => {
    setLoading(true);
    try {
      const res = await fetch("/api/v1/mcp/servers?page=1&pageSize=100", {
        credentials: "same-origin",
      });
      if (res.ok) {
        const data = (await res.json()) as { items: McpServerListItem[] };
        setItems(data.items);
      }
    } finally {
      setLoading(false);
    }
  }, []);

  useEffect(() => {
    void load();
  }, [load]);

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
          }),
        });
        if (!res.ok) {
          toast.error("更新状态失败");
          return;
        }
        toast.success(!item.enabled ? "已启用 MCP 服务" : "已停用 MCP 服务");
        void load();
      } finally {
        setBusyId(null);
      }
    },
    [csrfToken, load],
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
          toast.success(`连接成功，已同步 ${data.toolCount ?? 0} 个工具`);
          void load();
        } else {
          toast.error(data.error ?? "连接测试失败");
        }
      } finally {
        setBusyId(null);
      }
    },
    [csrfToken, load],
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
          toast.error("删除失败");
          return;
        }
        toast.success(`已删除 MCP 服务 ${item.name}`);
        void load();
      } finally {
        setBusyId(null);
      }
    },
    [csrfToken, load],
  );

  const filteredItems = useMemo(() => {
    const q = searchValue.trim().toLowerCase();
    return items.filter((item) => {
      if (q) {
        const hay = `${item.id} ${item.name} ${item.slug} ${transportTarget(item)}`.toLowerCase();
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
        title: "传输协议",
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
        title: "状态",
        singleSelect: true,
        value: statusFilter,
        onChange: setStatusFilter,
        options: [
          { label: "已启用", value: "enabled" },
          { label: "已停用", value: "disabled" },
        ],
      },
    ],
    [transportFilter, statusFilter],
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
            aria-label="全选"
            className="translate-y-[2px]"
          />
        ),
        cell: ({ row }) => (
          <Checkbox
            checked={row.getIsSelected()}
            onCheckedChange={(value) => {
              row.toggleSelected(!!value);
            }}
            aria-label="选择行"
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
        meta: { label: "MCP 服务" },
        header: ({ column }) => <DataTableColumnHeader column={column} title="MCP 服务" />,
        cell: ({ row }) => {
          const item = row.original;
          return (
            <div className="flex items-center gap-2">
              <Button
                variant="ghost"
                size="sm"
                className="-ms-2 h-auto max-w-64 justify-start gap-2.5 px-2 py-1 text-start font-normal hover:bg-muted/80"
                onClick={() => { setEditorState({ mode: "edit", serverId: item.id, initialTab: "properties" }); }
                }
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
              {item.isSystem ? (
                <Badge
                  variant="outline"
                  className="shrink-0 border-emerald-500/40 bg-emerald-500/10 text-[11px] text-emerald-600 dark:text-emerald-400"
                >
                  <Lock className="mr-1 size-3" />
                  内置
                </Badge>
              ) : null}
            </div>
          );
        },
      },
      {
        id: "transportType",
        accessorKey: "transportType",
        meta: { label: "传输协议" },
        header: ({ column }) => <DataTableColumnHeader column={column} title="传输协议" />,
        cell: ({ row }) => {
          const item = row.original;
          const target = transportTarget(item);
          return (
            <div className="min-w-0 space-y-0.5">
              <div className="flex items-center gap-1.5">
                <Badge variant="outline" className="mono text-[11px]">
                  {transportLabel(item.transportType)}
                </Badge>
                {item.hasCredentials ? (
                  <KeyRound className="size-3.5 text-muted-foreground" aria-label="凭据已加密" />
                ) : null}
              </div>
              <div
                className="mono max-w-56 truncate text-[11px] text-muted-foreground"
                title={target}
              >
                {target}
              </div>
            </div>
          );
        },
      },
      {
        id: "toolCount",
        accessorKey: "toolCount",
        meta: { label: "已发现工具" },
        header: ({ column }) => <DataTableColumnHeader column={column} title="已发现工具" />,
        cell: ({ row }) => (
          <span className="mono inline-flex items-center gap-1.5 text-xs font-medium tabular-nums">
            <Wrench className="size-3.5 text-muted-foreground" />
            {row.original.toolCount} 个
          </span>
        ),
      },
      {
        id: "scriptCount",
        accessorKey: "scriptCount",
        meta: { label: "脚本" },
        header: ({ column }) => <DataTableColumnHeader column={column} title="脚本" />,
        cell: ({ row }) => (
          <Button
            variant="ghost"
            size="sm"
            className="-ms-2 h-7 gap-1.5 px-2 text-xs font-medium text-primary hover:bg-muted/80"
            onClick={() => { setEditorState({
                mode: "edit",
                serverId: row.original.id,
                initialTab: "scripts",
              }); }
            }
          >
            <Code2 className="size-3.5" />
            <span>{row.original.scriptCount} 个脚本</span>
          </Button>
        ),
      },
      {
        id: "enabled",
        accessorKey: "enabled",
        meta: { label: "状态" },
        header: ({ column }) => <DataTableColumnHeader column={column} title="状态" />,
        cell: ({ row }) => <CatalogStatusBadge enabled={row.original.enabled} />,
      },
      {
        id: "actions",
        enableSorting: false,
        enableHiding: false,
        header: () => <span className="sr-only">操作</span>,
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
                    aria-label="操作"
                  >
                    <MoreVertical className="size-4" />
                  </Button>
                </DropdownMenuTrigger>
                <DropdownMenuContent align="end" className="w-44">
                  <DropdownMenuItem
                    onSelect={() => { setEditorState({ mode: "edit", serverId: item.id, initialTab: "properties" }); }
                    }
                  >
                    <Pencil className="size-4" />
                    编辑配置与脚本
                  </DropdownMenuItem>
                  <DropdownMenuItem onSelect={() => void handleTest(item.id)}>
                    <Play className="size-4" />
                    测试连接 & 同步工具
                  </DropdownMenuItem>
                  {item.isSystem ? (
                    <DropdownMenuItem asChild>
                      <Link to="/settings/mcp">
                        <Settings2 className="size-4" />
                        引擎与沙箱设置
                      </Link>
                    </DropdownMenuItem>
                  ) : null}
                  <DropdownMenuItem onSelect={() => void handleToggleEnabled(item)}>
                    {item.enabled ? (
                      <>
                        <Ban className="size-4 text-amber-500" />
                        停用服务
                      </>
                    ) : (
                      <>
                        <CheckCircle2 className="size-4 text-emerald-500" />
                        启用服务
                      </>
                    )}
                  </DropdownMenuItem>
                  {!item.isSystem ? (
                    <>
                      <DropdownMenuSeparator />
                      <DropdownMenuItem
                        className="text-destructive focus:text-destructive"
                        onSelect={() => void handleDelete(item)}
                      >
                        <Trash2 className="size-4" />
                        删除服务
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
    [busyId, handleDelete, handleTest, handleToggleEnabled],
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
            <h1 className="text-2xl font-bold tracking-tight">MCP 服务</h1>
            <p className="text-sm text-muted-foreground">
              管理上游 MCP 供给（Streamable HTTP / Legacy SSE / Stdio 及内置 Linguist 管理端 MCP）
            </p>
          </div>
          <div className="flex items-center gap-2">
            <Button variant="outline" size="sm" onClick={() => void load()} disabled={loading}>
              <RefreshCw className={`size-4 ${loading ? "animate-spin" : ""}`} />
              刷新
            </Button>
            <Button size="sm" onClick={() => { setEditorState({ mode: "create" }); }}>
              <Plus className="size-4" />
              新建 MCP 服务
            </Button>
          </div>
        </div>

        <DataTable
          columns={columns}
          data={filteredItems}
          isLoading={loading && items.length === 0}
          isFetching={loading && items.length > 0}
          searchValue={searchValue}
          onSearchChange={setSearchValue}
          searchPlaceholder="搜索名称、Slug、ID 或地址…"
          filters={filters}
          isFiltered={isFiltered}
          onResetFilters={() => {
            setSearchValue("");
            setTransportFilter([]);
            setStatusFilter([]);
          }}
          emptyMessage="暂无符合条件的 MCP 服务"
          sorting={sorting}
          onSortingChange={setSorting}
          enableRowSelection
          getRowId={(row) => row.id}
          pageSizeOptions={[12, 25, 50, 100]}
          initialPageSize={25}
        />
      </Main>

      {editorState ? (
        <McpServerEditorDialog
          mode={editorState.mode}
          serverId={editorState.mode === "edit" ? editorState.serverId : undefined}
          initialTab={editorState.mode === "edit" ? editorState.initialTab : "properties"}
          onSaved={() => void load()}
          onClose={() => { setEditorState(null); }}
        />
      ) : null}
    </>
  );
}
