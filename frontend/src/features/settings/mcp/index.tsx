import { useCallback, useEffect, useMemo, useState } from "react";
import {
  AlertTriangle,
  Check,
  Copy,
  Eye,
  EyeOff,
  RefreshCw,
  RotateCw,
  ShieldAlert,
} from "lucide-react";
import { toast } from "sonner";
import { useAuth } from "@/context/auth-provider";
import { ConfirmDialog } from "@/components/confirm-dialog";
import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from "@/components/ui/card";
import { Input } from "@/components/ui/input";
import { Skeleton } from "@/components/ui/skeleton";
import { Tabs, TabsContent, TabsList, TabsTrigger } from "@/components/ui/tabs";
import { ContentSection } from "../components/content-section";
import { fetchMcpInfo, rotateMcpToken, type McpInfo } from "./api";

const TOKEN_SOURCE_LABELS: Record<NonNullable<McpInfo["tokenSource"]>, string> = {
  database: "PostgreSQL 自动托管（可重置）",
  env: "环境变量 (LINGUIST_MCP_TOKEN)",
  config: "配置文件 ([mcp].token)",
  static: "内存临时令牌",
};

function maskMcpUrl(origin: string, path: string, token: string): string {
  const prefix = token.startsWith("lmcp_") ? "lmcp_" : "";
  return `${origin}${path}?token=${prefix}••••••••••••••••••••••••`;
}

export function McpSettings() {
  const { csrfToken, handleUnauthorized } = useAuth();
  const [info, setInfo] = useState<McpInfo | null>(null);
  const [loading, setLoading] = useState(true);
  const [rotating, setRotating] = useState(false);
  const [showToken, setShowToken] = useState(false);
  const [copiedKey, setCopiedKey] = useState<string | null>(null);
  const [confirmRotateOpen, setConfirmRotateOpen] = useState(false);
  const [errorMsg, setErrorMsg] = useState<string | null>(null);

  const loadInfo = useCallback(async (signal?: AbortSignal) => {
    setLoading(true);
    setErrorMsg(null);
    try {
      const data = await fetchMcpInfo(signal);
      setInfo(data);
    } catch (err) {
      if (err instanceof DOMException && err.name === "AbortError") return;
      const status =
        typeof err === "object" && err !== null && "status" in err
          ? Number(err.status)
          : 0;
      if (status === 401) {
        handleUnauthorized();
        return;
      }
      setErrorMsg(err instanceof Error ? err.message : "加载 MCP 配置失败");
    } finally {
      setLoading(false);
    }
  }, [handleUnauthorized]);

  useEffect(() => {
    const controller = new AbortController();
    void loadInfo(controller.signal);
    return () => {
      controller.abort();
    };
  }, [loadInfo]);

  const origin = typeof window !== "undefined" ? window.location.origin : "http://127.0.0.1:9527";
  const endpointBase = info ? `${origin}${info.path}` : `${origin}/mcp`;
  const tokenizedUrl = info?.token ? `${endpointBase}?token=${encodeURIComponent(info.token)}` : "";
  const displayedUrl = useMemo(() => {
    if (!info?.token) return "";
    return showToken ? tokenizedUrl : maskMcpUrl(origin, info.path, info.token);
  }, [info, origin, showToken, tokenizedUrl]);

  const urlSnippet = useMemo(
    () =>
      JSON.stringify(
        {
          mcpServers: {
            linguist: {
              type: "http",
              url: tokenizedUrl || `${endpointBase}?token=<token>`,
            },
          },
        },
        null,
        2,
      ),
    [endpointBase, tokenizedUrl],
  );

  const bearerSnippet = useMemo(
    () =>
      JSON.stringify(
        {
          mcpServers: {
            linguist: {
              type: "http",
              url: endpointBase,
              headers: {
                Authorization: `Bearer ${info?.token ?? "<token>"}`,
              },
            },
          },
        },
        null,
        2,
      ),
    [endpointBase, info?.token],
  );

  const copyText = async (key: string, text: string, label: string) => {
    try {
      await navigator.clipboard.writeText(text);
      setCopiedKey(key);
      toast.success(`已复制${label}`);
      setTimeout(() => {
        setCopiedKey((prev) => (prev === key ? null : prev));
      }, 1800);
    } catch {
      toast.error("剪贴板写入失败，请手动复制");
    }
  };

  const handleRotate = async () => {
    if (!csrfToken) return;
    setRotating(true);
    try {
      const updated = await rotateMcpToken(csrfToken);
      setInfo(updated);
      setShowToken(true);
      toast.success("已重置临时 MCP Token，旧连接链接已立即失效");
    } catch (err) {
      toast.error(err instanceof Error ? err.message : "重置 Token 失败");
    } finally {
      setRotating(false);
    }
  };

  return (
    <ContentSection
      title="API MCP"
      desc="参照 Cloudflare Code Mode（search + execute 双工具）暴露控制面 OpenAPI，供 AI 编码助手直接查询与编排。"
    >
      <div className="space-y-6">
        <Alert>
          <AlertTriangle className="size-4" />
          <AlertTitle>临时 Token 鉴权方案（后续将调整）</AlertTitle>
          <AlertDescription>
            当前 MCP 端点使用单 Token 鉴权作为临时过渡方案，后续将升级为正式认证与细粒度权限体系。请勿将带
            Token 的 URL 分享或提交到公共仓库。
          </AlertDescription>
        </Alert>

        {errorMsg ? (
          <Alert variant="destructive">
            <ShieldAlert className="size-4" />
            <AlertTitle>加载失败</AlertTitle>
            <AlertDescription>{errorMsg}</AlertDescription>
          </Alert>
        ) : null}

        <Card>
          <CardHeader className="flex flex-row flex-wrap items-start justify-between gap-2 space-y-0">
            <div>
              <CardTitle className="text-base">MCP 连接地址（带临时 Token）</CardTitle>
              <CardDescription>
                支持 URL 查询参数（<code className="mono">?token=...</code>）或{" "}
                <code className="mono">Authorization: Bearer</code> 请求头鉴权
              </CardDescription>
            </div>
            <div className="flex flex-wrap items-center gap-1.5">
              {info ? (
                <>
                  <Badge variant={info.enabled ? "secondary" : "destructive"}>
                    {info.enabled ? "已启用" : "未启用"}
                  </Badge>
                  <Badge variant="outline">{info.readOnly ? "只读模式" : "读写模式"}</Badge>
                  {info.redactSecrets ? <Badge variant="outline">密钥已脱敏</Badge> : null}
                </>
              ) : null}
              <Button
                type="button"
                variant="outline"
                size="sm"
                className="gap-1.5"
                onClick={() => {
                  void loadInfo();
                }}
                disabled={loading}
              >
                <RefreshCw className={loading ? "size-3.5 animate-spin" : "size-3.5"} />
                刷新
              </Button>
            </div>
          </CardHeader>
          <CardContent className="space-y-4">
            {loading && !info ? (
              <Skeleton className="h-24 w-full" />
            ) : info?.enabled && info.token ? (
              <>
                <div className="flex flex-col gap-2 sm:flex-row">
                  <Input
                    readOnly
                    value={displayedUrl}
                    aria-label="带 Token 的 MCP URL"
                    className="mono flex-1 text-xs"
                  />
                  <div className="flex items-center gap-2">
                    <Button
                      type="button"
                      variant="outline"
                      size="icon"
                      title={showToken ? "隐藏 Token" : "显示 Token"}
                      onClick={() => {
                        setShowToken((v) => !v);
                      }}
                    >
                      {showToken ? <EyeOff className="size-4" /> : <Eye className="size-4" />}
                    </Button>
                    <Button
                      type="button"
                      variant="secondary"
                      className="gap-1.5"
                      onClick={() => {
                        void copyText("url", tokenizedUrl, "带 Token 的 MCP URL");
                      }}
                    >
                      {copiedKey === "url" ? (
                        <Check className="size-4 text-emerald-500" />
                      ) : (
                        <Copy className="size-4" />
                      )}
                      复制 URL
                    </Button>
                    <Button
                      type="button"
                      variant="outline"
                      className="gap-1.5"
                      disabled={!info.canRotate || rotating}
                      title={
                        info.canRotate
                          ? "生成新 Token 并使旧 Token 立即失效"
                          : "当前 Token 由环境变量或配置文件固定，不可在界面重置"
                      }
                      onClick={() => {
                        setConfirmRotateOpen(true);
                      }}
                    >
                      <RotateCw className={rotating ? "size-4 animate-spin" : "size-4"} />
                      重置 Token
                    </Button>
                  </div>
                </div>
                <p className="text-xs text-muted-foreground">
                  Token 来源：
                  <span className="font-medium text-foreground">
                    {info.tokenSource ? TOKEN_SOURCE_LABELS[info.tokenSource] : "—"}
                  </span>
                  {info.tokenUpdatedAt
                    ? ` · 最近更新：${new Date(info.tokenUpdatedAt).toLocaleString("zh-CN", { hour12: false })}`
                    : ""}
                </p>
              </>
            ) : (
              <p className="text-sm text-muted-foreground">
                当前网关未启用 API MCP（请在 <code className="mono">config.toml</code> 中设置{" "}
                <code className="mono">[mcp].enabled = true</code> 并重启服务）。
              </p>
            )}
          </CardContent>
        </Card>

        {info?.enabled && info.token ? (
          <Card>
            <CardHeader>
              <CardTitle className="text-base">客户端快速接入配置</CardTitle>
              <CardDescription>适用于 Claude Code、Cursor、Windsurf 等 Streamable HTTP MCP 客户端</CardDescription>
            </CardHeader>
            <CardContent>
              <Tabs defaultValue="url">
                <TabsList>
                  <TabsTrigger value="url">URL 带 Token（直连）</TabsTrigger>
                  <TabsTrigger value="bearer">Bearer Header（推荐）</TabsTrigger>
                </TabsList>
                <TabsContent value="url" className="mt-3 space-y-2">
                  <div className="relative">
                    <pre className="mono overflow-x-auto rounded-lg border bg-muted/40 p-3 text-xs">
                      {showToken
                        ? urlSnippet
                        : urlSnippet.replace(tokenizedUrl, maskMcpUrl(origin, info.path, info.token))}
                    </pre>
                    <Button
                      type="button"
                      variant="outline"
                      size="sm"
                      className="absolute top-2 right-2 gap-1.5"
                      onClick={() => {
                        void copyText("url-json", urlSnippet, "客户端 JSON 配置");
                      }}
                    >
                      {copiedKey === "url-json" ? (
                        <Check className="size-3.5 text-emerald-500" />
                      ) : (
                        <Copy className="size-3.5" />
                      )}
                      复制配置
                    </Button>
                  </div>
                </TabsContent>
                <TabsContent value="bearer" className="mt-3 space-y-2">
                  <div className="relative">
                    <pre className="mono overflow-x-auto rounded-lg border bg-muted/40 p-3 text-xs">
                      {showToken
                        ? bearerSnippet
                        : bearerSnippet.replace(info.token, "lmcp_••••••••••••••••••••••••")}
                    </pre>
                    <Button
                      type="button"
                      variant="outline"
                      size="sm"
                      className="absolute top-2 right-2 gap-1.5"
                      onClick={() => {
                        void copyText("bearer-json", bearerSnippet, "Bearer JSON 配置");
                      }}
                    >
                      {copiedKey === "bearer-json" ? (
                        <Check className="size-3.5 text-emerald-500" />
                      ) : (
                        <Copy className="size-3.5" />
                      )}
                      复制配置
                    </Button>
                  </div>
                </TabsContent>
              </Tabs>
            </CardContent>
          </Card>
        ) : null}

        {info ? (
          <Card>
            <CardHeader>
              <CardTitle className="text-base">沙箱运行配额与安全策略</CardTitle>
              <CardDescription>独立 Boa JS/TS 沙箱资源上限（与代理转发热路径完全隔离）</CardDescription>
            </CardHeader>
            <CardContent>
              <dl className="grid grid-cols-2 gap-3 text-sm sm:grid-cols-4">
                <div className="rounded-lg border p-3">
                  <dt className="text-xs text-muted-foreground">单次 API 调用上限</dt>
                  <dd className="mono mt-1 font-semibold">{info.limits.maxApiCalls} 次</dd>
                </div>
                <div className="rounded-lg border p-3">
                  <dt className="text-xs text-muted-foreground">JS CPU 超时</dt>
                  <dd className="mono mt-1 font-semibold">{info.limits.cpuTimeoutMs} ms</dd>
                </div>
                <div className="rounded-lg border p-3">
                  <dt className="text-xs text-muted-foreground">总墙钟超时</dt>
                  <dd className="mono mt-1 font-semibold">{info.limits.wallTimeoutMs} ms</dd>
                </div>
                <div className="rounded-lg border p-3">
                  <dt className="text-xs text-muted-foreground">输出截断阈值</dt>
                  <dd className="mono mt-1 font-semibold">
                    {info.limits.maxOutputChars.toLocaleString()} 字符
                  </dd>
                </div>
              </dl>
            </CardContent>
          </Card>
        ) : null}
      </div>

      <ConfirmDialog
        open={confirmRotateOpen}
        onOpenChange={setConfirmRotateOpen}
        title="确认重置临时 MCP Token？"
        desc="重置后将立即生成新的临时 Token，所有正在使用旧 URL 或旧 Bearer Token 的 MCP 客户端都将立即失效。"
        confirmText="确认重置"
        destructive
        isLoading={rotating}
        handleConfirm={() => {
          setConfirmRotateOpen(false);
          void handleRotate();
        }}
      />
    </ContentSection>
  );
}
