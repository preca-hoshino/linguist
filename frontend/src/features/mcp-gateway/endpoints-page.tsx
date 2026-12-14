import { useCallback, useEffect, useMemo, useState } from "react";
import type { ColumnDef, SortingState } from "@tanstack/react-table";
import {
  Ban,
  CheckCircle2,
  Code2,
  Copy,
  GitCompareArrows,
  MoreVertical,
  Pencil,
  Plus,
  RefreshCw,
  RotateCw,
  Trash2,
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
  McpEndpointEditorDialog,
  type McpBindingRow,
  type McpEditorTab,
  type McpEndpointListItem,
  type McpServerListItem,
} from "./mcp-editor-dialog";

export function McpEndpointsPage() {
  const { csrfToken } = useAuth();
  const [items, setItems] = useState<McpEndpointListItem[]>([]);
  const [servers, setServers] = useState<McpServerListItem[]>([]);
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

  const origin =
    typeof window !== "undefined" ? window.location.origin : "http://127.0.0.1:9527";

  const load = useCallback(async () => {
    setLoading(true);
    try {
      const [epRes, srvRes] = await Promise.all([
        fetch("/api/v1/mcp/endpoints?page=1&pageSize=100", { credentials: "same-origin" }),
        fetch("/api/v1/mcp/servers?page=1&pageSize=100", { credentials: "same-origin" }),
      ]);
      if (epRes.ok) {
        const d = (await epRes.json()) as { items: McpEndpointListItem[] };
        setItems(d.items);
      }
      if (srvRes.ok) {
        const d = (await srvRes.json()) as { items: McpServerListItem[] };
        setServers(d.items);
      }
    } finally {
      setLoading(false);
    }
  }, []);

  useEffect(() => {
    void load();
  }, [load]);

  const handleToggleEnabled = useCallback(
    async (item: McpEndpointListItem) => {
      setBusyId(item.id);
      try {
        const detailRes = await fetch(
          `/api/v1/mcp/endpoints/detail?id=${encodeURIComponent(item.id)}`,
          { credentials: "same-origin" },
        );
        if (!detailRes.ok) {
          toast.error("读取入口配置失败");
          return;
        }
        const detail = (await detailRes.json()) as {
          item: {
            id: string;
            slug: string;
            name: string;
            icon: string;
            allowQueryToken: boolean;
            bindings: McpBindingRow[];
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
            bindings: detail.item.bindings,
          }),
        });
        if (!res.ok) {
          toast.error("更新状态失败");
          return;
        }
        toast.success(!item.enabled ? "已启用 MCP 入口" : "已停用 MCP 入口");
        void load();
      } finally {
        setBusyId(null);
      }
    },
    [csrfToken, load],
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
          toast.error("轮换 API Key 失败");
          return;
        }
        toast.success("已生成新 API Key（旧 Key 保留 10 分钟宽限期）");
      } finally {
        setBusyId(null);
      }
    },
    [csrfToken],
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
          toast.error("删除失败");
          return;
        }
        toast.success(`已删除 MCP 入口 ${item.name}`);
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
        const hay = `${item.id} ${item.name} ${item.slug}`.toLowerCase();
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
    [statusFilter],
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
        meta: { label: "MCP 入口" },
        header: ({ column }) => <DataTableColumnHeader column={column} title="MCP 入口" />,
        cell: ({ row }) => {
          const ep = row.original;
          return (
            <Button
              variant="ghost"
              size="sm"
              className="-ms-2 h-auto max-w-64 justify-start gap-2.5 px-2 py-1 text-start font-normal hover:bg-muted/80"
              onClick={() => { setEditorState({ mode: "edit", endpointId: ep.id, initialTab: "properties" }); }
              }
            >
              <EntityDisplay
                id={ep.id}
                slug={ep.slug}
                name={ep.name}
                icon={ep.icon}
                subtitle={`/mcp/${ep.slug}`}
                size={24}
              />
            </Button>
          );
        },
      },
      {
        id: "endpointUrl",
        accessorKey: "slug",
        meta: { label: "HTTP 接入地址" },
        header: () => "HTTP 接入地址",
        cell: ({ row }) => {
          const fullUrl = `${origin}/mcp/${row.original.slug}`;
          return (
            <button
              type="button"
              className="group mono inline-flex max-w-64 items-center gap-1.5 rounded-md px-1.5 py-1 text-xs text-muted-foreground transition-colors hover:bg-muted/80 hover:text-foreground"
              title="点击复制接入地址"
              onClick={(e) => {
                e.stopPropagation();
                void navigator.clipboard.writeText(fullUrl);
                toast.success("已复制接入地址");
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
        meta: { label: "转发映射" },
        header: ({ column }) => <DataTableColumnHeader column={column} title="转发映射" />,
        cell: ({ row }) => (
          <span className="mono inline-flex items-center gap-1.5 text-xs font-medium tabular-nums">
            <GitCompareArrows className="size-3.5 text-muted-foreground" />
            {row.original.bindingCount} 个绑定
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
                endpointId: row.original.id,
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
        id: "authMode",
        accessorKey: "allowQueryToken",
        meta: { label: "鉴权方式" },
        header: () => "鉴权方式",
        cell: ({ row }) => (
          <Badge variant="outline" className="mono text-[11px] font-normal">
            {row.original.allowQueryToken ? "Bearer / ?token=" : "Bearer"}
          </Badge>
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
                    aria-label="操作"
                  >
                    <MoreVertical className="size-4" />
                  </Button>
                </DropdownMenuTrigger>
                <DropdownMenuContent align="end" className="w-44">
                  <DropdownMenuItem
                    onSelect={() => { setEditorState({ mode: "edit", endpointId: ep.id, initialTab: "properties" }); }
                    }
                  >
                    <Pencil className="size-4" />
                    配置映射与脚本
                  </DropdownMenuItem>
                  <DropdownMenuItem
                    onSelect={() => {
                      void navigator.clipboard.writeText(`${origin}/mcp/${ep.slug}`);
                      toast.success("已复制接入地址");
                    }}
                  >
                    <Copy className="size-4" />
                    复制接入 URL
                  </DropdownMenuItem>
                  <DropdownMenuItem onSelect={() => void handleRotateKey(ep.id)}>
                    <RotateCw className="size-4" />
                    轮换 API Key
                  </DropdownMenuItem>
                  <DropdownMenuItem onSelect={() => void handleToggleEnabled(ep)}>
                    {ep.enabled ? (
                      <>
                        <Ban className="size-4 text-amber-500" />
                        停用入口
                      </>
                    ) : (
                      <>
                        <CheckCircle2 className="size-4 text-emerald-500" />
                        启用入口
                      </>
                    )}
                  </DropdownMenuItem>
                  <DropdownMenuSeparator />
                  <DropdownMenuItem
                    className="text-destructive focus:text-destructive"
                    onSelect={() => void handleDelete(ep)}
                  >
                    <Trash2 className="size-4" />
                    删除入口
                  </DropdownMenuItem>
                </DropdownMenuContent>
              </DropdownMenu>
            </div>
          );
        },
      },
    ],
    [busyId, handleDelete, handleRotateKey, handleToggleEnabled, origin],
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
            <h1 className="text-2xl font-bold tracking-tight">MCP 入口</h1>
            <p className="text-sm text-muted-foreground">
              管理独立于模型项目的 HTTP 下游接入点（/mcp/&#123;slug&#125;），配置 API Key 与 1:1 / 1:N 转发映射
            </p>
          </div>
          <div className="flex items-center gap-2">
            <Button variant="outline" size="sm" onClick={() => void load()} disabled={loading}>
              <RefreshCw className={`size-4 ${loading ? "animate-spin" : ""}`} />
              刷新
            </Button>
            <Button size="sm" onClick={() => { setEditorState({ mode: "create" }); }}>
              <Plus className="size-4" />
              新建 MCP 入口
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
          searchPlaceholder="搜索入口名称、Slug 或 ID…"
          filters={filters}
          isFiltered={isFiltered}
          onResetFilters={() => {
            setSearchValue("");
            setStatusFilter([]);
          }}
          emptyMessage="暂无符合条件的 MCP 入口"
          sorting={sorting}
          onSortingChange={setSorting}
          enableRowSelection
          getRowId={(row) => row.id}
          pageSizeOptions={[12, 25, 50, 100]}
          initialPageSize={25}
        />
      </Main>

      {editorState ? (
        <McpEndpointEditorDialog
          mode={editorState.mode}
          endpointId={editorState.mode === "edit" ? editorState.endpointId : undefined}
          servers={servers}
          initialTab={editorState.mode === "edit" ? editorState.initialTab : "properties"}
          onSaved={() => void load()}
          onClose={() => { setEditorState(null); }}
        />
      ) : null}
    </>
  );
}
