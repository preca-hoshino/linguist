import { useCallback, useEffect, useMemo, useState, type SubmitEvent } from "react";
import { Link, useSearchParams } from "react-router";
import {
  ChevronLeft,
  ChevronRight,
  Copy,
  ExternalLink,
  RefreshCw,
  Search as SearchIcon,
  X,
} from "lucide-react";
import { toast } from "sonner";
import { useAuth } from "@/context/auth-provider";
import { Header } from "@/components/layout/header";
import { Main } from "@/components/layout/main";
import { ProfileDropdown } from "@/components/profile-dropdown";
import { Search } from "@/components/search";
import { GithubLink } from "@/components/github-link";
import { RealtimeStatusBadge } from "@/components/realtime-status-badge";
import { LanguageSwitch } from "@/components/language-switch";
import { ThemeSwitch } from "@/components/theme-switch";
import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { Skeleton } from "@/components/ui/skeleton";
import { Switch } from "@/components/ui/switch";
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from "@/components/ui/table";
import { CatalogError, catalogErrorMessage, listGlobalScripts } from "./api";
import {
  catalogPath,
  useCatalogRequest,
  type CatalogResource,
  type GlobalScriptItem,
  type ScriptOwnerType,
} from "./types";

const OWNER_TYPE_LABELS: Record<ScriptOwnerType, string> = {
  provider: "提供商",
  provider_model: "提供商模型",
  project: "项目",
  project_model: "项目调用模型",
  route: "路由规则",
};

const OWNER_RESOURCE_MAP: Record<ScriptOwnerType, CatalogResource> = {
  provider: "providers",
  provider_model: "provider-models",
  project: "projects",
  project_model: "project-models",
  route: "routes",
};

function copyParams(source: URLSearchParams, keys: readonly string[]) {
  const copy = new URLSearchParams();
  for (const key of keys) {
    const val = source.get(key);
    if (val) copy.set(key, val);
  }
  return copy;
}

function formatDateTime(iso: string): string {
  const d = new Date(iso);
  if (Number.isNaN(d.getTime())) return iso;
  return d.toLocaleString("zh-CN", { hour12: false });
}

export function ScriptsPage() {
  const { handleUnauthorized } = useAuth();
  const [parameters, setParameters] = useSearchParams();
  const [attempt, setAttempt] = useState(0);

  const filterKeys = ["q", "owner_type", "include_deleted"] as const;
  const filterParameters = copyParams(parameters, filterKeys);
  const listParameters = copyParams(parameters, [...filterKeys, "page"]);
  const filterQuery = filterParameters.toString();
  const listQuery = listParameters.toString();
  const includeDeleted = parameters.get("include_deleted") === "true";
  const ownerType = parameters.get("owner_type") ?? "";

  const request = useCallback(
    (signal: AbortSignal) => listGlobalScripts(listQuery, signal),
    [listQuery],
  );
  const result = useCatalogRequest(request, attempt);

  useEffect(() => {
    if (result?.error instanceof CatalogError && result.error.status === 401) {
      handleUnauthorized();
    }
  }, [result?.error, handleUnauthorized]);

  const refresh = useCallback(() => {
    setAttempt((v) => v + 1);
  }, []);

  function applyFilters(event: SubmitEvent<HTMLFormElement>) {
    event.preventDefault();
    const input = new FormData(event.currentTarget);
    const next = new URLSearchParams();
    const q = input.get("q");
    if (typeof q === "string" && q.trim()) next.set("q", q.trim());
    if (ownerType) next.set("owner_type", ownerType);
    if (includeDeleted) next.set("include_deleted", "true");
    setParameters(next);
  }

  function pagePath(page: number) {
    const next = new URLSearchParams(filterParameters);
    if (page > 1) next.set("page", String(page));
    const q = next.toString();
    return q ? `/scripts?${q}` : "/scripts";
  }

  const items: GlobalScriptItem[] = useMemo(() => result?.data?.items ?? [], [result?.data?.items]);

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
            <h1 className="text-2xl font-bold tracking-tight">脚本列表</h1>
            <p className="text-sm text-muted-foreground">
              全局检索所有目录对象关联的生命周期脚本、短 Hash、导出钩子与软删除归档记录。
            </p>
          </div>
          <Button type="button" variant="outline" size="sm" className="gap-1.5" onClick={refresh}>
            <RefreshCw className="size-3.5" />
            刷新
          </Button>
        </div>

        <form
          key={filterQuery}
          className="flex flex-wrap items-center gap-2"
          role="search"
          onSubmit={applyFilters}
        >
          <div className="relative">
            <SearchIcon className="pointer-events-none absolute start-2.5 top-2 size-3.5 text-muted-foreground" />
            <Input
              className="h-8 w-56 ps-8 lg:w-72"
              type="search"
              name="q"
              aria-label="搜索脚本名称、代号、短 Hash 或归属对象"
              placeholder="搜索脚本名称、代号或短 Hash…"
              autoComplete="off"
              maxLength={200}
              defaultValue={filterParameters.get("q") ?? ""}
            />
          </div>

          <Select
            value={ownerType || "__all__"}
            onValueChange={(val) => {
              const next = new URLSearchParams(filterParameters);
              if (val === "__all__") next.delete("owner_type");
              else next.set("owner_type", val);
              setParameters(next);
            }}
          >
            <SelectTrigger className="h-8 w-40 text-xs">
              <SelectValue placeholder="全部归属类型" />
            </SelectTrigger>
            <SelectContent>
              <SelectItem value="__all__">全部归属类型</SelectItem>
              <SelectItem value="provider">提供商</SelectItem>
              <SelectItem value="provider_model">提供商模型</SelectItem>
              <SelectItem value="project">项目</SelectItem>
              <SelectItem value="project_model">项目调用模型</SelectItem>
              <SelectItem value="route">路由规则</SelectItem>
            </SelectContent>
          </Select>

          <label className="flex cursor-pointer items-center gap-1.5 px-1 text-xs text-muted-foreground">
            <Switch
              size="sm"
              checked={includeDeleted}
              onCheckedChange={(checked) => {
                const next = new URLSearchParams(filterParameters);
                if (checked) next.set("include_deleted", "true");
                else next.delete("include_deleted");
                setParameters(next);
              }}
            />
            <Label className="cursor-pointer text-xs font-normal">显示已删除</Label>
          </label>

          <Button variant="secondary" size="sm" type="submit" className="h-8">
            搜索
          </Button>
          {filterQuery ? (
            <Button variant="ghost" size="sm" className="h-8 gap-1" asChild>
              <Link to="/scripts">
                清除
                <X className="size-3.5" />
              </Link>
            </Button>
          ) : null}
        </form>

        {!result ? (
          <div className="space-y-3">
            <Skeleton className="h-8 w-80" />
            <Skeleton className="h-64 w-full" />
          </div>
        ) : !result.data ? (
          <Alert variant="destructive">
            <AlertTitle>加载脚本列表失败</AlertTitle>
            <AlertDescription>{catalogErrorMessage(result.error)}</AlertDescription>
          </Alert>
        ) : (
          <div className="space-y-4">
            <div className="overflow-hidden rounded-md border">
              <Table>
                <TableHeader>
                  <TableRow>
                    <TableHead>短 Hash</TableHead>
                    <TableHead>脚本名称 / 代号</TableHead>
                    <TableHead>归属对象</TableHead>
                    <TableHead>状态</TableHead>
                    <TableHead>导出钩子</TableHead>
                    <TableHead>标签</TableHead>
                    <TableHead>更新时间</TableHead>
                    <TableHead className="text-end">操作</TableHead>
                  </TableRow>
                </TableHeader>
                <TableBody>
                  {items.length > 0 ? (
                    items.map((item) => {
                      const targetUrl = catalogPath(OWNER_RESOURCE_MAP[item.ownerType], {
                        edit: item.ownerId,
                      });
                      return (
                        <TableRow key={item.id} className={item.isDeleted ? "opacity-65" : undefined}>
                          <TableCell>
                            <button
                              type="button"
                              className="mono inline-flex items-center gap-1 rounded border bg-muted/50 px-1.5 py-0.5 text-[11px] text-muted-foreground transition-colors hover:border-primary/40 hover:text-foreground"
                              onClick={() => {
                                void navigator.clipboard.writeText(item.id);
                                toast.success(`已复制短 Hash: ${item.id}`);
                              }}
                            >
                              <span>{item.id}</span>
                              <Copy className="size-2.5 opacity-60" />
                            </button>
                          </TableCell>
                          <TableCell>
                            <div className="min-w-0">
                              <div className="truncate font-medium">{item.name || item.slug}</div>
                              <div className="mono truncate text-xs text-muted-foreground">
                                {item.slug}
                              </div>
                            </div>
                          </TableCell>
                          <TableCell>
                            <div className="space-y-0.5">
                              <div className="flex items-center gap-1.5">
                                <Badge variant="outline" className="px-1.5 py-0 text-[10px]">
                                  {OWNER_TYPE_LABELS[item.ownerType]}
                                </Badge>
                                <Link
                                  to={targetUrl}
                                  className="text-sm text-primary hover:underline"
                                >
                                  {item.ownerName || item.ownerSlug}
                                </Link>
                              </div>
                              <div className="mono text-[11px] text-muted-foreground">
                                {item.ownerSlug} · {item.ownerId}
                              </div>
                            </div>
                          </TableCell>
                          <TableCell>
                            {item.isDeleted ? (
                              <Badge variant="outline" className="text-muted-foreground">
                                已删除
                              </Badge>
                            ) : (
                              <Badge variant={item.enabled ? "secondary" : "outline"}>
                                {item.enabled ? "已启用" : "已停用"}
                              </Badge>
                            )}
                          </TableCell>
                          <TableCell>
                            {item.derivedHooks.length > 0 ? (
                              <span className="mono text-xs text-muted-foreground">
                                {item.derivedHooks.join(", ")}
                              </span>
                            ) : (
                              <span className="text-muted-foreground">—</span>
                            )}
                          </TableCell>
                          <TableCell>
                            {item.derivedTags.length > 0 ? (
                              <div className="flex flex-wrap gap-1">
                                {item.derivedTags.slice(0, 3).map((t) => (
                                  <Badge
                                    key={t}
                                    variant="outline"
                                    className="mono px-1.5 py-0 text-[11px] font-normal"
                                  >
                                    {t}
                                  </Badge>
                                ))}
                              </div>
                            ) : (
                              <span className="text-muted-foreground">—</span>
                            )}
                          </TableCell>
                          <TableCell className="mono text-xs text-muted-foreground">
                            {formatDateTime(item.updatedAt)}
                          </TableCell>
                          <TableCell className="text-end">
                            <Button variant="ghost" size="sm" className="h-7 gap-1 px-2" asChild>
                              <Link to={targetUrl}>
                                <ExternalLink className="size-3" />
                                打开归属对象
                              </Link>
                            </Button>
                          </TableCell>
                        </TableRow>
                      );
                    })
                  ) : (
                    <TableRow>
                      <TableCell colSpan={8} className="h-24 text-center text-muted-foreground">
                        暂无脚本记录
                      </TableCell>
                    </TableRow>
                  )}
                </TableBody>
              </Table>
            </div>

            {result.data.page > 1 || result.data.hasNext ? (
              <nav className="flex items-center justify-end gap-2" aria-label="分页">
                <Button
                  variant="outline"
                  size="sm"
                  className="gap-1"
                  disabled={result.data.page <= 1}
                  asChild={result.data.page > 1}
                >
                  {result.data.page > 1 ? (
                    <Link to={pagePath(result.data.page - 1)}>
                      <ChevronLeft className="size-4" />
                      上一页
                    </Link>
                  ) : (
                    <span>
                      <ChevronLeft className="size-4" />
                      上一页
                    </span>
                  )}
                </Button>
                <span className="px-2 text-sm text-muted-foreground">
                  第 {result.data.page} 页
                </span>
                <Button
                  variant="outline"
                  size="sm"
                  className="gap-1"
                  disabled={!result.data.hasNext}
                  asChild={result.data.hasNext}
                >
                  {result.data.hasNext ? (
                    <Link to={pagePath(result.data.page + 1)}>
                      下一页
                      <ChevronRight className="size-4" />
                    </Link>
                  ) : (
                    <span>
                      下一页
                      <ChevronRight className="size-4" />
                    </span>
                  )}
                </Button>
              </nav>
            ) : null}
          </div>
        )}
      </Main>
    </>
  );
}
