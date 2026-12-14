import { useEffect, useMemo, useState } from "react";
import {
  Activity,
  AlertTriangle,
  CheckCircle2,
  Coins,
  Database,
  GitCompareArrows,
  Layers,
  Network,
  Plug,
  ShieldAlert,
  Timer,
  Wrench,
  XCircle,
} from "lucide-react";
import { Badge } from "@/components/ui/badge";
import { cn, formatShortDateTime } from "@/lib/utils";
import { formatCompactNumber, formatMs, type MonitoringQueryParams } from "../../api";
import { useMonitoringColors } from "../../palette";
import { ChartCard } from "../chart-card";
import { DonutChart } from "../charts/donut-chart";
import { HorizontalBarChart } from "../charts/horizontal-bar-chart";
import { LineAreaChart } from "../charts/line-area-chart";
import { ScatterChart } from "../charts/scatter-chart";
import { StackedBarChart } from "../charts/stacked-bar-chart";
import { SectionGroup } from "../section-group";
import { StatKpiCard } from "../stat-kpi-card";

function buildQs(params: MonitoringQueryParams): string {
  const s = new URLSearchParams();
  s.set("range", params.range);
  if (params.startTime) s.set("start_time", params.startTime);
  if (params.endTime) s.set("end_time", params.endTime);
  return `?${s.toString()}`;
}

function formatBytes(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes <= 0) return "0 B";
  if (bytes >= 1_073_741_824) return `${(bytes / 1_073_741_824).toFixed(2)} GB`;
  if (bytes >= 1_048_576) return `${(bytes / 1_048_576).toFixed(1)} MB`;
  if (bytes >= 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  return `${Math.round(bytes)} B`;
}

function transportLabel(raw: string): string {
  switch (raw) {
    case "streamable_http":
      return "Streamable HTTP";
    case "sse":
      return "Legacy SSE";
    case "stdio":
      return "Stdio";
    case "builtin":
      return "Builtin Admin";
    default:
      return raw;
  }
}

function errorLayerLabel(layer: string): string {
  switch (layer) {
    case "transport":
      return "Layer 1 · 传输/网关";
    case "jsonrpc":
      return "Layer 2 · JSON-RPC";
    case "tool":
      return "Layer 3 · Tool isError";
    default:
      return layer;
  }
}

interface McpUsageResponse {
  summary: { businessCalls: number; protocolCalls: number; totalBytes: number };
  buckets: { label: string; businessCalls: number; protocolCalls: number }[];
  byTransport: { name: string; count: number }[];
  byMethod: { name: string; count: number }[];
  topTools: {
    serverId: string;
    serverName: string;
    toolName: string;
    count: number;
    avgResponseBytes: number;
  }[];
}

export function McpUsageView({ queryParams }: { queryParams: MonitoringQueryParams }) {
  const colors = useMonitoringColors();
  const [data, setData] = useState<McpUsageResponse | null>(null);
  const [loading, setLoading] = useState(true);

  useEffect(() => {
    const c = new AbortController();
    setLoading(true);
    fetch(`/api/v1/stats/monitoring/mcp/usage${buildQs(queryParams)}`, {
      credentials: "same-origin",
      signal: c.signal,
    })
      .then((r) => (r.ok ? (r.json() as Promise<McpUsageResponse>) : null))
      .then((d) => {
        if (d) setData(d);
      })
      .catch(() => {})
      .finally(() => {
        if (!c.signal.aborted) setLoading(false);
      });
    return () => { c.abort(); };
  }, [queryParams]);

  const businessCalls = data?.summary.businessCalls ?? 0;
  const protocolCalls = data?.summary.protocolCalls ?? 0;
  const totalCalls = businessCalls + protocolCalls;
  const businessRatio = totalCalls > 0 ? (businessCalls / totalCalls) * 100 : 100;
  const totalBytes = data?.summary.totalBytes ?? 0;
  const avgPayloadBytes = totalCalls > 0 ? totalBytes / totalCalls : 0;

  const bucketPoints = useMemo(
    () =>
      (data?.buckets ?? []).map((b) => ({
        label: b.label,
        values: {
          business: b.businessCalls,
          protocol: b.protocolCalls,
        },
      })),
    [data],
  );

  const transportSlices = useMemo(
    () =>
      (data?.byTransport ?? []).map((t) => ({
        key: t.name,
        label: transportLabel(t.name),
        subLabel: t.name,
        value: t.count,
        color:
          t.name === "streamable_http"
            ? colors.token("blue")
            : t.name === "sse"
              ? colors.token("amber")
              : t.name === "stdio"
                ? colors.token("violet")
                : colors.token("emerald"),
      })),
    [data, colors],
  );

  const methodSlices = useMemo(
    () =>
      (data?.byMethod ?? []).map((m) => ({
        key: m.name,
        label: m.name,
        value: m.count,
        color: colors.entity(m.name),
      })),
    [data, colors],
  );

  const topToolItems = useMemo(
    () =>
      (data?.topTools ?? []).slice(0, 10).map((t, i) => ({
        key: `${t.serverId}-${t.toolName}-${i}`,
        label: t.toolName || "(protocol)",
        subLabel: `${t.serverName} · 均回包 ${formatBytes(t.avgResponseBytes)}`,
        value: t.count,
        color: colors.entity(t.serverId),
      })),
    [data, colors],
  );

  return (
    <div className="space-y-6">
      <div className="grid grid-cols-1 gap-4 sm:grid-cols-2 lg:grid-cols-4">
        <StatKpiCard
          loading={loading && !data}
          title="MCP 业务调用"
          value={formatCompactNumber(businessCalls)}
          exactValue={`${businessCalls.toLocaleString("en-US")} calls`}
          subValue={`总调用 ${totalCalls.toLocaleString("en-US")} 次`}
          helpText="剔除 initialize / tools/list / ping 等控制帧后的实际工具与资源调用"
          icon={<Plug className="size-4" />}
        />
        <StatKpiCard
          loading={loading && !data}
          title="协议控制帧"
          value={formatCompactNumber(protocolCalls)}
          exactValue={`${protocolCalls.toLocaleString("en-US")} frames`}
          subValue="initialize · tools/list · ping"
          helpText="MCP 握手、能力探测与保活心跳帧数量"
          icon={<Layers className="size-4" />}
        />
        <StatKpiCard
          loading={loading && !data}
          title="总载荷吞吐"
          value={formatBytes(totalBytes)}
          subValue={`单次平均 ${formatBytes(avgPayloadBytes)}`}
          helpText="MCP 请求与响应 JSON-RPC 载荷字节总和"
          icon={<Database className="size-4" />}
        />
        <StatKpiCard
          loading={loading && !data}
          title="业务调用占比"
          value={businessRatio.toFixed(1)}
          unit="%"
          progress={{
            value: businessRatio,
            tone: "green",
            leftLabel: `业务 ${formatCompactNumber(businessCalls)}`,
            rightLabel: `协议 ${formatCompactNumber(protocolCalls)}`,
          }}
          helpText="业务调用占全部 MCP 帧的比例，比例越高代表长连接复用效率越好"
          icon={<Activity className="size-4" />}
        />
      </div>

      <SectionGroup
        title="① 调用趋势与传输协议分布"
        subtitle="追踪业务工具调用与协议控制帧变化，对比 4 种上游传输格式流量占比"
      >
        <ChartCard
          title="MCP 调用趋势（业务调用 vs 协议帧）"
          description="按时间桶统计工具业务调用与协议握手/探测帧"
          span={2}
          loading={loading && !data}
          empty={bucketPoints.length === 0 || totalCalls === 0}
        >
          <StackedBarChart
            data={bucketPoints}
            series={[
              { key: "business", label: "业务调用", color: colors.token("emerald") },
              { key: "protocol", label: "协议控制帧", color: colors.token("sky") },
            ]}
            formatValue={(v) => `${Math.round(v).toLocaleString()} 次`}
            height={230}
            syncId="mcp-usage"
          />
        </ChartCard>

        <ChartCard
          title="上游传输协议分布"
          description="Streamable HTTP / Legacy SSE / Stdio / Builtin"
          loading={loading && !data}
          empty={transportSlices.length === 0}
        >
          <DonutChart
            slices={transportSlices}
            centerLabel="总调用"
            formatValue={(v) => formatCompactNumber(v)}
          />
        </ChartCard>
      </SectionGroup>

      <SectionGroup
        title="② 工具热点排行与 JSON-RPC 方法构成"
        subtitle="识别高频工具及其平均回包体积，洞察客户端方法调用偏好"
      >
        <ChartCard
          title="热门 MCP 工具 Top 10"
          description="按业务调用次数排序，附带所属服务与平均响应字节"
          span={2}
          loading={loading && !data}
          empty={topToolItems.length === 0}
        >
          <HorizontalBarChart
            items={topToolItems}
            formatValue={(v) => `${Math.round(v).toLocaleString()} 次`}
            showRank
            showShare
          />
        </ChartCard>

        <ChartCard
          title="JSON-RPC 方法分布"
          description="tools/call、resources/read、tools/list 等方法占比"
          loading={loading && !data}
          empty={methodSlices.length === 0}
        >
          <DonutChart
            slices={methodSlices}
            centerLabel="RPC"
            formatValue={(v) => formatCompactNumber(v)}
          />
        </ChartCard>
      </SectionGroup>
    </div>
  );
}

interface McpPerformanceResponse {
  buckets: {
    label: string;
    p50Ms: number;
    p95Ms: number;
    sessionInitMs: number;
    gatewayOverheadMs: number;
  }[];
  byServer: {
    serverId: string;
    serverName: string;
    calls: number;
    p50Ms: number;
    p95Ms: number;
  }[];
}

interface McpForwardingResponse {
  summary: { totalCalls: number; fallbackCalls: number; activeBindings: number };
  mappings: {
    endpointId: string;
    endpointName: string;
    serverId: string;
    serverName: string;
    calls: number;
    fallbacks: number;
    successes: number;
  }[];
}

export function McpPerformanceForwardingView({
  queryParams,
}: {
  queryParams: MonitoringQueryParams;
}) {
  const colors = useMonitoringColors();
  const [perf, setPerf] = useState<McpPerformanceResponse | null>(null);
  const [fwd, setFwd] = useState<McpForwardingResponse | null>(null);
  const [loading, setLoading] = useState(true);

  useEffect(() => {
    const c = new AbortController();
    setLoading(true);
    const qs = buildQs(queryParams);
    void Promise.all([
      fetch(`/api/v1/stats/monitoring/mcp/performance${qs}`, {
        credentials: "same-origin",
        signal: c.signal,
      })
        .then((r) => (r.ok ? (r.json() as Promise<McpPerformanceResponse>) : null))
        .then((d) => {
          if (d) setPerf(d);
        })
        .catch(() => {}),
      fetch(`/api/v1/stats/monitoring/mcp/forwarding${qs}`, {
        credentials: "same-origin",
        signal: c.signal,
      })
        .then((r) => (r.ok ? (r.json() as Promise<McpForwardingResponse>) : null))
        .then((d) => {
          if (d) setFwd(d);
        })
        .catch(() => {}),
    ]).finally(() => {
      if (!c.signal.aborted) setLoading(false);
    });
    return () => { c.abort(); };
  }, [queryParams]);

  const { avgP50, avgP95, avgOverhead } = useMemo(() => {
    const valid = (perf?.buckets ?? []).filter((b) => b.p50Ms > 0 || b.p95Ms > 0);
    if (valid.length === 0) return { avgP50: 0, avgP95: 0, avgOverhead: 0 };
    const p50 = valid.reduce((a, b) => a + b.p50Ms, 0) / valid.length;
    const p95 = valid.reduce((a, b) => a + b.p95Ms, 0) / valid.length;
    const oh = valid.reduce((a, b) => a + b.gatewayOverheadMs, 0) / valid.length;
    return { avgP50: p50, avgP95: p95, avgOverhead: oh };
  }, [perf]);

  const latencyLinePoints = useMemo(
    () =>
      (perf?.buckets ?? []).map((b) => ({
        label: b.label,
        values: {
          p50: b.p50Ms,
          p95: b.p95Ms,
        },
      })),
    [perf],
  );

  const overheadPoints = useMemo(
    () =>
      (perf?.buckets ?? []).map((b) => ({
        label: b.label,
        values: {
          gatewayOverhead: b.gatewayOverheadMs,
          sessionInit: b.sessionInitMs,
        },
      })),
    [perf],
  );

  const serverScatterPoints = useMemo(
    () =>
      (perf?.byServer ?? []).map((s) => ({
        key: s.serverId,
        label: s.serverName,
        subLabel: `${s.calls.toLocaleString()} 次调用`,
        x: s.p50Ms,
        y: s.p95Ms,
        size: s.calls,
        color: colors.entity(s.serverId),
      })),
    [perf, colors],
  );

  const mappingBarItems = useMemo(
    () =>
      (fwd?.mappings ?? []).slice(0, 10).map((m, i) => {
        const rate = m.calls > 0 ? (m.successes / m.calls) * 100 : 100;
        return {
          key: `${m.endpointId}-${m.serverId}-${i}`,
          label: `${m.endpointName} → ${m.serverName}`,
          subLabel: `成功率 ${rate.toFixed(1)}%${m.fallbacks > 0 ? ` · 备选切换 ${m.fallbacks} 次` : ""}`,
          value: m.calls,
          color: colors.entity(m.endpointId),
        };
      }),
    [fwd, colors],
  );

  const totalFwdCalls = fwd?.summary.totalCalls ?? 0;
  const fallbackCalls = fwd?.summary.fallbackCalls ?? 0;
  const fallbackRate = totalFwdCalls > 0 ? (fallbackCalls / totalFwdCalls) * 100 : 0;

  return (
    <div className="space-y-6">
      <div className="grid grid-cols-1 gap-4 sm:grid-cols-2 lg:grid-cols-4">
        <StatKpiCard
          loading={loading && !perf}
          title="端到端延迟 P50"
          value={formatMs(avgP50)}
          subValue={`网关平均开销 ${avgOverhead.toFixed(1)} ms`}
          helpText="时间窗口内 MCP 工具执行的 P50 中位耗时"
          icon={<Timer className="size-4" />}
        />
        <StatKpiCard
          loading={loading && !perf}
          title="端到端尾延迟 P95"
          value={formatMs(avgP95)}
          subValue={`覆盖 ${perf?.byServer.length ?? 0} 个上游服务`}
          tone={avgP95 > 1000 ? "amber" : "default"}
          helpText="时间窗口内 95% 分位耗时，用于发现慢工具与长尾抖动"
          icon={<Activity className="size-4" />}
        />
        <StatKpiCard
          loading={loading && !fwd}
          title="活跃转发绑定"
          value={(fwd?.summary.activeBindings ?? 0).toLocaleString()}
          subValue={`转发总调用 ${formatCompactNumber(totalFwdCalls)} 次`}
          helpText="当前已启用的 MCP 入口 → 上游服务直转/聚合映射条目数"
          icon={<GitCompareArrows className="size-4" />}
        />
        <StatKpiCard
          loading={loading && !fwd}
          title="主备切换 (Fallback)"
          value={fallbackCalls.toLocaleString()}
          subValue={`切换占比 ${fallbackRate.toFixed(2)}%`}
          tone={fallbackCalls > 0 ? "amber" : "green"}
          helpText="主上游异常时自动切换至绑定备用 MCP 服务的次数"
          icon={<Network className="size-4" />}
        />
      </div>

      <SectionGroup
        title="① 工具执行延迟与网关开销拆解"
        subtitle="区分上游工具执行耗时、网关脚本处理开销与会话初始化耗时"
      >
        <ChartCard
          title="端到端执行延迟趋势（P50 / P95）"
          description="P50 中位耗时与 P95 长尾耗时曲线"
          span={2}
          loading={loading && !perf}
          empty={latencyLinePoints.length === 0}
        >
          <LineAreaChart
            data={latencyLinePoints}
            series={[
              { key: "p50", label: "P50 延迟", color: colors.token("teal"), area: true },
              { key: "p95", label: "P95 延迟", color: colors.token("amber"), dashed: true },
            ]}
            formatValue={(v) => formatMs(v)}
            height={230}
            syncId="mcp-perf"
          />
        </ChartCard>

        <ChartCard
          title="网关附加开销拆解"
          description="网关调度/脚本耗时 vs 上游会话建连耗时"
          loading={loading && !perf}
          empty={overheadPoints.length === 0}
        >
          <StackedBarChart
            data={overheadPoints}
            series={[
              { key: "gatewayOverhead", label: "网关开销", color: colors.token("indigo") },
              { key: "sessionInit", label: "会话初始化", color: colors.token("pink") },
            ]}
            formatValue={(v) => formatMs(v)}
            height={230}
            syncId="mcp-perf"
          />
        </ChartCard>
      </SectionGroup>

      <SectionGroup
        title="② 上游服务延迟画像与入口转发映射"
        subtitle="散点气泡对比各 MCP 服务 P50/P95 性能表现与调用量级，右侧展示入口到服务的单层映射流量"
        columns={2}
      >
        <ChartCard
          title="各 MCP 服务延迟散点（P50 vs P95）"
          description="气泡大小代表调用量，越靠近左下角响应越快越稳"
          loading={loading && !perf}
          empty={serverScatterPoints.length === 0}
        >
          <ScatterChart
            points={serverScatterPoints}
            xLabel="P50 延迟"
            yLabel="P95 延迟"
            formatX={(v) => formatMs(v)}
            formatY={(v) => formatMs(v)}
            formatSize={(v) => `${Math.round(v).toLocaleString()} 次`}
            height={250}
          />
        </ChartCard>

        <ChartCard
          title="MCP 入口 → 上游服务转发流量"
          description="直转（1:1）与聚合（1:N）绑定调用分布及成功率"
          loading={loading && !fwd}
          empty={mappingBarItems.length === 0}
        >
          <HorizontalBarChart
            items={mappingBarItems}
            formatValue={(v) => `${Math.round(v).toLocaleString()} 次`}
            showRank
            showShare
          />
        </ChartCard>
      </SectionGroup>
    </div>
  );
}

interface McpErrorsResponse {
  summary: {
    transportErrors: number;
    rpcErrors: number;
    toolErrors: number;
    totalErrors: number;
  };
  buckets: {
    label: string;
    transportErrors: number;
    rpcErrors: number;
    toolErrors: number;
  }[];
  topFailingTools: {
    serverId: string;
    serverName: string;
    toolName: string;
    errorLayer: string;
    count: number;
  }[];
}

export function McpErrorsView({ queryParams }: { queryParams: MonitoringQueryParams }) {
  const colors = useMonitoringColors();
  const [data, setData] = useState<McpErrorsResponse | null>(null);
  const [loading, setLoading] = useState(true);

  useEffect(() => {
    const c = new AbortController();
    setLoading(true);
    fetch(`/api/v1/stats/monitoring/mcp/errors${buildQs(queryParams)}`, {
      credentials: "same-origin",
      signal: c.signal,
    })
      .then((r) => (r.ok ? (r.json() as Promise<McpErrorsResponse>) : null))
      .then((d) => {
        if (d) setData(d);
      })
      .catch(() => {})
      .finally(() => {
        if (!c.signal.aborted) setLoading(false);
      });
    return () => { c.abort(); };
  }, [queryParams]);

  const totalErrors = data?.summary.totalErrors ?? 0;
  const transportErrors = data?.summary.transportErrors ?? 0;
  const rpcErrors = data?.summary.rpcErrors ?? 0;
  const toolErrors = data?.summary.toolErrors ?? 0;

  const bucketPoints = useMemo(
    () =>
      (data?.buckets ?? []).map((b) => ({
        label: b.label,
        values: {
          transport: b.transportErrors,
          jsonrpc: b.rpcErrors,
          tool: b.toolErrors,
        },
      })),
    [data],
  );

  const layerSlices = useMemo(
    () =>
      [
        {
          key: "transport",
          label: "传输 / 网关错误",
          subLabel: "Layer 1",
          value: transportErrors,
          color: colors.token("rose"),
        },
        {
          key: "jsonrpc",
          label: "JSON-RPC 协议错误",
          subLabel: "Layer 2",
          value: rpcErrors,
          color: colors.token("amber"),
        },
        {
          key: "tool",
          label: "工具业务 isError",
          subLabel: "Layer 3",
          value: toolErrors,
          color: colors.token("violet"),
        },
      ].filter((s) => s.value > 0),
    [transportErrors, rpcErrors, toolErrors, colors],
  );

  const failingToolItems = useMemo(
    () =>
      (data?.topFailingTools ?? []).slice(0, 10).map((t, i) => ({
        key: `${t.serverId}-${t.toolName}-${t.errorLayer}-${i}`,
        label: t.toolName || "(protocol)",
        subLabel: `${t.serverName} · ${errorLayerLabel(t.errorLayer)}`,
        value: t.count,
        color:
          t.errorLayer === "transport"
            ? colors.token("rose")
            : t.errorLayer === "jsonrpc"
              ? colors.token("amber")
              : colors.token("violet"),
      })),
    [data, colors],
  );

  return (
    <div className="space-y-6">
      <div className="grid grid-cols-1 gap-4 sm:grid-cols-2 lg:grid-cols-4">
        <StatKpiCard
          loading={loading && !data}
          title="MCP 异常总数"
          value={totalErrors.toLocaleString()}
          tone={totalErrors > 0 ? "red" : "green"}
          subValue="三层错误汇总（传输 + RPC + 工具）"
          icon={<AlertTriangle className="size-4" />}
        />
        <StatKpiCard
          loading={loading && !data}
          title="Layer 1 · 传输/网关"
          value={transportErrors.toLocaleString()}
          subValue="HTTP 4xx/5xx · 超时 · 子进程退出"
          tone={transportErrors > 0 ? "red" : "default"}
          icon={<ShieldAlert className="size-4" />}
        />
        <StatKpiCard
          loading={loading && !data}
          title="Layer 2 · JSON-RPC"
          value={rpcErrors.toLocaleString()}
          subValue="协议解析失败 · -32601 / -32602"
          tone={rpcErrors > 0 ? "amber" : "default"}
          icon={<XCircle className="size-4" />}
        />
        <StatKpiCard
          loading={loading && !data}
          title="Layer 3 · Tool isError"
          value={toolErrors.toLocaleString()}
          subValue="HTTP 200 但工具返回 isError: true"
          icon={<Wrench className="size-4" />}
        />
      </div>

      <SectionGroup
        title="① 三层错误趋势与占比"
        subtitle="区分基础设施故障（Layer 1）、协议不兼容（Layer 2）与工具业务拒答（Layer 3）"
      >
        <ChartCard
          title="MCP 三层错误时间分布"
          description="按时间桶堆叠展示传输层、JSON-RPC 层与工具业务层报错"
          span={2}
          loading={loading && !data}
          empty={bucketPoints.length === 0 || totalErrors === 0}
        >
          <StackedBarChart
            data={bucketPoints}
            series={[
              { key: "transport", label: "传输 / 网关", color: colors.token("rose") },
              { key: "jsonrpc", label: "JSON-RPC", color: colors.token("amber") },
              { key: "tool", label: "Tool isError", color: colors.token("violet") },
            ]}
            formatValue={(v) => `${Math.round(v).toLocaleString()} 次`}
            height={230}
          />
        </ChartCard>

        <ChartCard
          title="三层错误构成"
          description="各错误层占比统计"
          loading={loading && !data}
          empty={layerSlices.length === 0}
        >
          <DonutChart
            slices={layerSlices}
            centerLabel="异常"
            formatValue={(v) => `${Math.round(v).toLocaleString()} 次`}
          />
        </ChartCard>
      </SectionGroup>

      <SectionGroup
        title="② 高频报错工具排行"
        subtitle="快速定位报错最集中的工具、所属上游服务与错误层归因"
      >
        <ChartCard
          title="高频报错工具 Top 10"
          description="按报错次数排序，柱色对应三层错误归因"
          fullWidth
          loading={loading && !data}
          empty={failingToolItems.length === 0}
        >
          <HorizontalBarChart
            items={failingToolItems}
            formatValue={(v) => `${Math.round(v).toLocaleString()} 次`}
            showRank
            showShare
          />
        </ChartCard>
      </SectionGroup>
    </div>
  );
}

interface McpCostResponse {
  summary: { totalAmount: number };
  buckets: { label: string; currency: string; amount: number }[];
  byEndpoint: {
    endpointId: string;
    endpointName: string;
    currency: string;
    amount: number;
  }[];
}

interface McpSessionsResponse {
  summary: {
    totalServers: number;
    totalEndpoints: number;
    activeInflight: number;
    cachedCapabilities: number;
  };
  capabilities: {
    serverId: string;
    serverName: string;
    protocolVersion: string | null;
    toolCount: number;
    syncedAt: string;
    lastError: string | null;
  }[];
}

export function McpCostSessionsView({
  queryParams,
}: {
  queryParams: MonitoringQueryParams;
}) {
  const colors = useMonitoringColors();
  const [cost, setCost] = useState<McpCostResponse | null>(null);
  const [sessions, setSessions] = useState<McpSessionsResponse | null>(null);
  const [loading, setLoading] = useState(true);

  useEffect(() => {
    const c = new AbortController();
    setLoading(true);
    const qs = buildQs(queryParams);
    void Promise.all([
      fetch(`/api/v1/stats/monitoring/mcp/cost${qs}`, {
        credentials: "same-origin",
        signal: c.signal,
      })
        .then((r) => (r.ok ? (r.json() as Promise<McpCostResponse>) : null))
        .then((d) => {
          if (d) setCost(d);
        })
        .catch(() => {}),
      fetch(`/api/v1/stats/monitoring/mcp/sessions${qs}`, {
        credentials: "same-origin",
        signal: c.signal,
      })
        .then((r) => (r.ok ? (r.json() as Promise<McpSessionsResponse>) : null))
        .then((d) => {
          if (d) setSessions(d);
        })
        .catch(() => {}),
    ]).finally(() => {
      if (!c.signal.aborted) setLoading(false);
    });
    return () => { c.abort(); };
  }, [queryParams]);

  const primaryCurrency = cost?.byEndpoint[0]?.currency ?? cost?.buckets[0]?.currency ?? "CNY";
  const totalAmount = cost?.summary.totalAmount ?? 0;

  const costBucketPoints = useMemo(() => {
    const byLabel = new Map<string, number>();
    for (const b of cost?.buckets ?? []) {
      byLabel.set(b.label, (byLabel.get(b.label) ?? 0) + b.amount);
    }
    return Array.from(byLabel.entries()).map(([label, amount]) => ({
      label,
      values: { cost: amount },
    }));
  }, [cost]);

  const endpointCostItems = useMemo(
    () =>
      (cost?.byEndpoint ?? []).map((e) => ({
        key: e.endpointId,
        label: e.endpointName,
        subLabel: e.currency,
        value: e.amount,
        color: colors.entity(e.endpointId),
      })),
    [cost, colors],
  );

  const capabilities = sessions?.capabilities ?? [];

  return (
    <div className="space-y-6">
      <div className="grid grid-cols-1 gap-4 sm:grid-cols-2 lg:grid-cols-4">
        <StatKpiCard
          loading={loading && !cost}
          title="MCP 窗口累计费用"
          value={`${primaryCurrency} ${totalAmount.toFixed(2)}`}
          subValue="按次 / Credits / 时长脚本核算"
          helpText="由 onMcpCost 脚本或工具单价核算出的 MCP 调用账单总额"
          icon={<Coins className="size-4" />}
        />
        <StatKpiCard
          loading={loading && !sessions}
          title="在途 MCP 会话"
          value={(sessions?.summary.activeInflight ?? 0).toLocaleString()}
          subValue="实时执行中的工具/协议请求"
          icon={<Network className="size-4" />}
        />
        <StatKpiCard
          loading={loading && !sessions}
          title="MCP 拓扑规模"
          value={((sessions?.summary.totalServers ?? 0) + (sessions?.summary.totalEndpoints ?? 0)).toLocaleString()}
          splitItems={[
            { label: "上游服务", value: String(sessions?.summary.totalServers ?? 0) },
            { label: "下游入口", value: String(sessions?.summary.totalEndpoints ?? 0) },
          ]}
          icon={<Plug className="size-4" />}
        />
        <StatKpiCard
          loading={loading && !sessions}
          title="能力发现缓存"
          value={(sessions?.summary.cachedCapabilities ?? 0).toLocaleString()}
          subValue={`共发现 ${capabilities.reduce((acc, cap) => acc + cap.toolCount, 0)} 个工具`}
          icon={<Timer className="size-4" />}
        />
      </div>

      <SectionGroup
        title="① MCP 费用趋势与入口成本归因"
        subtitle="追踪每日工具调用费用走势，并按 MCP 入口分摊核算"
      >
        <ChartCard
          title="MCP 费用趋势"
          description={`窗口内按日汇总（${primaryCurrency}）`}
          span={2}
          loading={loading && !cost}
          empty={costBucketPoints.length === 0 || totalAmount <= 0}
        >
          <StackedBarChart
            data={costBucketPoints}
            series={[{ key: "cost", label: "MCP 费用", color: colors.token("emerald") }]}
            formatValue={(v) => `${primaryCurrency} ${v.toFixed(3)}`}
            height={230}
          />
        </ChartCard>

        <ChartCard
          title="按 MCP 入口归因"
          description="各下游接入点消耗占比"
          loading={loading && !cost}
          empty={endpointCostItems.length === 0}
        >
          <HorizontalBarChart
            items={endpointCostItems}
            formatValue={(v) => `${primaryCurrency} ${v.toFixed(2)}`}
            showRank
            showShare
          />
        </ChartCard>
      </SectionGroup>

      <SectionGroup
        title="② 上游能力发现快照"
        subtitle="独立于目录版本号（catalog_state.revision）维护的工具列表与协议握手状态"
      >
        <ChartCard
          title="上游 MCP 服务能力清单"
          description="展示协议版本、已同步工具数量与最近同步状态"
          fullWidth
          expandable={false}
          loading={loading && !sessions}
          empty={capabilities.length === 0}
        >
          <div className="divide-y rounded-lg border">
            {capabilities.map((cap) => (
              <div
                key={cap.serverId}
                className="flex flex-wrap items-center justify-between gap-3 px-4 py-3 text-sm transition-colors hover:bg-muted/30"
              >
                <div className="flex min-w-0 items-center gap-3">
                  {cap.lastError ? (
                    <XCircle className="size-4 shrink-0 text-destructive" />
                  ) : (
                    <CheckCircle2 className="size-4 shrink-0 text-emerald-500" />
                  )}
                  <div className="min-w-0">
                    <div className="truncate font-medium text-foreground">{cap.serverName}</div>
                    <div className="mono truncate text-xs text-muted-foreground">
                      {cap.serverId} · 协议 {cap.protocolVersion ?? "未协商"} · 同步于{" "}
                      {formatShortDateTime(cap.syncedAt)}
                    </div>
                  </div>
                </div>
                <div className="flex shrink-0 items-center gap-2.5">
                  <Badge variant="secondary" className="mono text-xs">
                    <Wrench className="mr-1 size-3" />
                    {cap.toolCount} tools
                  </Badge>
                  <Badge
                    variant={cap.lastError ? "destructive" : "outline"}
                    className={cn(
                      "text-xs",
                      !cap.lastError && "text-emerald-600 dark:text-emerald-400",
                    )}
                  >
                    {cap.lastError ? "同步异常" : "已就绪"}
                  </Badge>
                </div>
              </div>
            ))}
          </div>
        </ChartCard>
      </SectionGroup>
    </div>
  );
}
