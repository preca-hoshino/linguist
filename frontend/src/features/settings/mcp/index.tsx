import { useCallback, useEffect, useMemo, useState } from "react";
import {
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
import { Card, CardContent, CardHeader, CardTitle } from "@/components/ui/card";
import { Input } from "@/components/ui/input";
import { Skeleton } from "@/components/ui/skeleton";
import { Tabs, TabsContent, TabsList, TabsTrigger } from "@/components/ui/tabs";
import { ContentSection } from "../components/content-section";
import { fetchMcpInfo, rotateMcpToken, type McpInfo } from "./api";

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
    <ContentSection title="MCP" desc="Token 可读写，请勿分享。">
      <div className="space-y-6">
        {errorMsg ? (
          <Alert variant="destructive">
            <ShieldAlert className="size-4" />
            <AlertTitle>加载失败</AlertTitle>
            <AlertDescription>{errorMsg}</AlertDescription>
          </Alert>
        ) : null}

        <Card>
          <CardHeader className="flex flex-row flex-wrap items-start justify-between gap-2 space-y-0">
            <CardTitle className="text-base">连接地址</CardTitle>
            <div className="flex items-center gap-2">
              {info && !info.enabled ? <Badge variant="destructive">未启用</Badge> : null}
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
              </>
            ) : (
              <p className="text-sm text-muted-foreground">
                {info?.enabled ? "未配置 Token" : "MCP 未启用"}
              </p>
            )}
          </CardContent>
        </Card>

        {info?.enabled && info.token ? (
          <Card>
            <CardHeader>
              <CardTitle className="text-base">客户端配置</CardTitle>
            </CardHeader>
            <CardContent>
              <Tabs defaultValue="url">
                <TabsList>
                  <TabsTrigger value="url">URL Token</TabsTrigger>
                  <TabsTrigger value="bearer">Bearer Token</TabsTrigger>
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

      </div>

      <ConfirmDialog
        open={confirmRotateOpen}
        onOpenChange={setConfirmRotateOpen}
        title="确认重置临时 MCP Token？"
        desc="旧 Token 立即失效，客户端需更新配置。"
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
