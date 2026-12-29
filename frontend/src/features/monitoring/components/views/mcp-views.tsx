import { useEffect, useMemo, useState, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import {
  Activity,
  AlertTriangle,
  ArrowRight,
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
import { currencyFlag } from "@/lib/currency";
import { useRealtime } from "@/context/realtime-provider";
import { streamBatchRead } from "@/lib/batch";
import { cn } from "@/lib/utils";
import {
  formatCompactNumber,
  formatMoney,
  formatMs,
  type MonitoringQueryParams,
} from "../../api";
import { useMonitoringColors } from "../../palette";
import { ChartCard } from "../chart-card";
import { DonutChart } from "../charts/donut-chart";
import { HorizontalBarChart } from "../charts/horizontal-bar-chart";
import { LineAreaChart } from "../charts/line-area-chart";
import { StackedBarChart } from "../charts/stacked-bar-chart";
import { MonitoringEntityCell } from "../entity-link";
import { SectionGroup } from "../section-group";
import { StatKpiCard } from "../stat-kpi-card";

function batchParams(params: MonitoringQueryParams): Record<string, unknown> {
  return {
    range: params.range,
    ...(params.startTime ? { startTime: params.startTime } : {}),
    ...(params.endTime ? { endTime: params.endTime } : {}),
  };
}

function formatBytes(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes <= 0) return "0 B";
  if (bytes >= 1_073_741_824) return `${(bytes / 1_073_741_824).toFixed(2)} GB`;
  if (bytes >= 1_048_576) return `${(bytes / 1_048_576).toFixed(1)} MB`;
  if (bytes >= 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  return `${Math.round(bytes)} B`;
}

function McpServerToolRow({
  serverId,
  serverSlug,
  serverName,
  serverIcon,
  toolName,
  toolSub,
}: {
  serverId: string;
  serverSlug?: string;
  serverName: string;
  serverIcon?: string;
  toolName: string;
  toolSub?: ReactNode;
}) {
  return (
    <div className="flex min-w-0 flex-wrap items-center justify-between gap-x-3 gap-y-1.5">
      <div className="min-w-0">
        <MonitoringEntityCell
          entity={{
            id: serverId,
            slug: serverSlug || serverId,
            name: serverName,
            icon: serverIcon || "plug",
            to: `/mcp-servers?edit=${encodeURIComponent(serverId)}`,
          }}
        />
      </div>
      <div className="flex min-w-0 shrink-0 flex-col items-end justify-center gap-0.5 text-end">
        <span className="mono max-w-44 truncate text-xs font-medium text-foreground" title={toolName}>
          {toolName}
        </span>
        {toolSub}
      </div>
    </div>
  );
}

interface McpUsageResponse {
  summary: { businessCalls: number; protocolCalls: number; totalBytes: number };
  buckets: { label: string; businessCalls: number; protocolCalls: number }[];
  byTransport: { name: string; count: number }[];
  byMethod: { name: string; count: number }[];
  topTools: {
    serverId: string;
    serverSlug?: string;
    serverName: string;
    serverIcon?: string;
    toolName: string;
    count: number;
    avgResponseBytes: number;
  }[];
}

export function McpUsageView({ queryParams }: { queryParams: MonitoringQueryParams }) {
  const { t } = useTranslation();
  const colors = useMonitoringColors();
  const [data, setData] = useState<McpUsageResponse | null>(null);
  const [loading, setLoading] = useState(true);

  useEffect(() => {
    const controller = new AbortController();
    setLoading(true);
    void streamBatchRead(
      [{ id: "usage", op: "monitoring.mcp.usage", params: batchParams(queryParams) }],
      {
        signal: controller.signal,
        onItem: (item) => {
          if (item.status === 200) setData(item.body as McpUsageResponse);
        },
        onDone: () => {
          if (!controller.signal.aborted) setLoading(false);
        },
      },
    ).catch(() => {
      if (!controller.signal.aborted) setLoading(false);
    });
    return () => { controller.abort(); };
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
      (data?.byTransport ?? []).map((tr) => ({
        key: tr.name,
        label: t(`monitoring.mcp.transports.${tr.name}` as never, { defaultValue: tr.name }),
        subLabel: tr.name,
        value: tr.count,
        color:
          tr.name === "streamable_http"
            ? colors.token("blue")
            : tr.name === "sse"
              ? colors.token("amber")
              : tr.name === "stdio"
                ? colors.token("violet")
                : colors.token("emerald"),
      })),
    [data, colors, t],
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
      (data?.topTools ?? []).slice(0, 10).map((tool, i) => {
        const displayTool = tool.toolName || "(protocol)";
        return {
          key: `${tool.serverId}-${tool.toolName}-${i}`,
          label: displayTool,
          leading: (
            <McpServerToolRow
              serverId={tool.serverId}
              serverSlug={tool.serverSlug}
              serverName={tool.serverName}
              serverIcon={tool.serverIcon}
              toolName={displayTool}
            />
          ),
          subLabel: t("monitoring.mcp.usage.avgResponseSub", {
            bytes: formatBytes(tool.avgResponseBytes),
          }),
          value: tool.count,
          color: colors.entity(tool.serverId),
        };
      }),
    [data, colors, t],
  );

  return (
    <div className="space-y-6">
      <div className="grid grid-cols-1 gap-4 sm:grid-cols-2 lg:grid-cols-4">
        <StatKpiCard
          loading={loading && !data}
          title={t("monitoring.mcp.usage.kpiBusiness")}
          value={formatCompactNumber(businessCalls)}
          exactValue={`${businessCalls.toLocaleString("en-US")} calls`}
          subValue={t("monitoring.mcp.usage.kpiBusinessSub", {
            total: totalCalls.toLocaleString("en-US"),
          })}
          helpText={t("monitoring.mcp.usage.kpiBusinessHelp")}
          icon={<Plug className="size-4" />}
        />
        <StatKpiCard
          loading={loading && !data}
          title={t("monitoring.mcp.usage.kpiProtocol")}
          value={formatCompactNumber(protocolCalls)}
          exactValue={`${protocolCalls.toLocaleString("en-US")} frames`}
          subValue={t("monitoring.mcp.usage.kpiProtocolSub")}
          helpText={t("monitoring.mcp.usage.kpiProtocolHelp")}
          icon={<Layers className="size-4" />}
        />
        <StatKpiCard
          loading={loading && !data}
          title={t("monitoring.mcp.usage.kpiThroughput")}
          value={formatBytes(totalBytes)}
          subValue={t("monitoring.mcp.usage.kpiThroughputSub", {
            avg: formatBytes(avgPayloadBytes),
          })}
          helpText={t("monitoring.mcp.usage.kpiThroughputHelp")}
          icon={<Database className="size-4" />}
        />
        <StatKpiCard
          loading={loading && !data}
          title={t("monitoring.mcp.usage.kpiBusinessRatio")}
          value={businessRatio.toFixed(1)}
          unit="%"
          progress={{
            value: businessRatio,
            tone: "green",
            leftLabel: `${t("monitoring.mcp.callsShort")} ${formatCompactNumber(businessCalls)}`,
            rightLabel: `${t("monitoring.mcp.protocolShort")} ${formatCompactNumber(protocolCalls)}`,
          }}
          helpText={t("monitoring.mcp.usage.kpiBusinessRatioHelp")}
          icon={<Activity className="size-4" />}
        />
      </div>

      <SectionGroup
        title={t("monitoring.mcp.usage.secTrendTitle")}
        subtitle={t("monitoring.mcp.usage.secTrendSub")}
        columns={2}
      >
        <ChartCard
          title={t("monitoring.mcp.usage.chartTrendTitle")}
          helpText={t("monitoring.mcp.usage.chartTrendDesc")}
          loading={loading && !data}
          empty={bucketPoints.length === 0 || totalCalls === 0}
        >
          <StackedBarChart
            data={bucketPoints}
            series={[
              {
                key: "business",
                label: t("monitoring.mcp.usage.seriesBusiness"),
                color: colors.token("emerald"),
              },
              {
                key: "protocol",
                label: t("monitoring.mcp.usage.seriesProtocol"),
                color: colors.token("sky"),
              },
            ]}
            allowDecimals={false}
            formatValue={(v) =>
              t("monitoring.mcp.callsUnit", {
                count: Math.round(v).toLocaleString() as never,
              })
            }
            height={230}
            syncId="mcp-usage"
          />
        </ChartCard>

        <ChartCard
          title={t("monitoring.mcp.usage.chartTransportTitle")}
          helpText={t("monitoring.mcp.usage.chartTransportDesc")}
          loading={loading && !data}
          empty={transportSlices.length === 0}
        >
          <DonutChart
            slices={transportSlices}
            centerLabel={t("monitoring.mcp.usage.centerTotal")}
            formatValue={(v) => formatCompactNumber(v)}
          />
        </ChartCard>
      </SectionGroup>

      <SectionGroup
        title={t("monitoring.mcp.usage.secHotTitle")}
        subtitle={t("monitoring.mcp.usage.secHotSub")}
        columns={2}
      >
        <ChartCard
          title={t("monitoring.mcp.usage.chartTopToolsTitle")}
          helpText={t("monitoring.mcp.usage.chartTopToolsDesc")}
          loading={loading && !data}
          empty={topToolItems.length === 0}
        >
          <HorizontalBarChart
            items={topToolItems}
            formatValue={(v) =>
              t("monitoring.mcp.callsUnit", {
                count: Math.round(v).toLocaleString() as never,
              })
            }
            showRank
            showShare
          />
        </ChartCard>

        <ChartCard
          title={t("monitoring.mcp.usage.chartMethodsTitle")}
          helpText={t("monitoring.mcp.usage.chartMethodsDesc")}
          loading={loading && !data}
          empty={methodSlices.length === 0}
        >
          <DonutChart
            slices={methodSlices}
            centerLabel={t("monitoring.mcp.usage.centerRpc")}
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
    avgMs: number | null;
    p50Ms: number | null;
    p90Ms: number | null;
    p95Ms: number | null;
    p99Ms: number | null;
    sessionInitMs: number | null;
    gatewayOverheadMs: number | null;
    upstreamFirstByteMs: number | null;
  }[];
  byServer: {
    serverId: string;
    serverSlug?: string;
    serverName: string;
    serverIcon?: string;
    calls: number;
    avgMs?: number;
    p50Ms: number;
    p95Ms: number;
  }[];
}

interface McpForwardingResponse {
  summary: { totalCalls: number; fallbackCalls: number; activeBindings: number };
  mappings: {
    endpointId: string;
    endpointSlug?: string;
    endpointName: string;
    endpointIcon?: string;
    serverId: string;
    serverSlug?: string;
    serverName: string;
    serverIcon?: string;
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
  const { t } = useTranslation();
  const colors = useMonitoringColors();
  const [perf, setPerf] = useState<McpPerformanceResponse | null>(null);
  const [fwd, setFwd] = useState<McpForwardingResponse | null>(null);
  const [loading, setLoading] = useState(true);

  useEffect(() => {
    const controller = new AbortController();
    setLoading(true);
    void streamBatchRead(
      [
        { id: "performance", op: "monitoring.mcp.performance", params: batchParams(queryParams) },
        { id: "forwarding", op: "monitoring.mcp.forwarding", params: batchParams(queryParams) },
      ],
      {
        signal: controller.signal,
        onItem: (item) => {
          if (item.status !== 200) return;
          if (item.id === "performance") setPerf(item.body as McpPerformanceResponse);
          if (item.id === "forwarding") setFwd(item.body as McpForwardingResponse);
        },
        onDone: () => {
          if (!controller.signal.aborted) setLoading(false);
        },
      },
    ).catch(() => {
      if (!controller.signal.aborted) setLoading(false);
    });
    return () => { controller.abort(); };
  }, [queryParams]);

  const { avgP50, avgP95, avgOverhead } = useMemo(() => {
    const valid = (perf?.buckets ?? []).filter(
      (b) => (b.p50Ms ?? 0) > 0 || (b.p95Ms ?? 0) > 0,
    );
    if (valid.length === 0) return { avgP50: 0, avgP95: 0, avgOverhead: 0 };
    const p50 = valid.reduce((a, b) => a + (b.p50Ms ?? 0), 0) / valid.length;
    const p95 = valid.reduce((a, b) => a + (b.p95Ms ?? 0), 0) / valid.length;
    const oh = valid.reduce((a, b) => a + (b.gatewayOverheadMs ?? 0), 0) / valid.length;
    return { avgP50: p50, avgP95: p95, avgOverhead: oh };
  }, [perf]);

  const latencyLinePoints = useMemo(
    () =>
      (perf?.buckets ?? []).map((b) => ({
        label: b.label,
        values: {
          p99: b.p99Ms,
          p95: b.p95Ms,
          p90: b.p90Ms,
          p50: b.p50Ms,
          avg: b.avgMs,
        },
      })),
    [perf],
  );
  const hasLatencyData = latencyLinePoints.some(
    (point) => point.values.p50 != null || point.values.p95 != null,
  );

  const overheadPoints = useMemo(
    () =>
      (perf?.buckets ?? []).map((b) => ({
        label: b.label,
        values: {
          gatewayOverhead: b.gatewayOverheadMs ?? 0,
          sessionInit: b.sessionInitMs ?? 0,
        },
      })),
    [perf],
  );

  const serverLatencyItems = useMemo(
    () =>
      [...(perf?.byServer ?? [])]
        .sort((a, b) => b.p95Ms - a.p95Ms || b.calls - a.calls)
        .slice(0, 10)
        .map((s) => ({
          key: s.serverId,
          label: s.serverName,
          leading: (
            <MonitoringEntityCell
              entity={{
                id: s.serverId,
                slug: s.serverSlug || s.serverId,
                name: s.serverName,
                icon: s.serverIcon || "plug",
                to: `/mcp-servers?edit=${encodeURIComponent(s.serverId)}`,
              }}
            />
          ),
          subLabel: t("monitoring.mcp.perf.serverLatencySub", {
            p50: formatMs(s.p50Ms),
            calls: s.calls.toLocaleString(),
          }),
          value: s.p95Ms,
          color: colors.entity(s.serverId),
        })),
    [perf, colors, t],
  );

  const mappingBarItems = useMemo(
    () =>
      (fwd?.mappings ?? []).slice(0, 10).map((m, i) => {
        const rate = m.calls > 0 ? (m.successes / m.calls) * 100 : 100;
        const fallbackPart =
          m.fallbacks > 0
            ? t("monitoring.mcp.perf.mappingFallback", { count: m.fallbacks })
            : "";
        return {
          key: `${m.endpointId}-${m.serverId}-${i}`,
          label: `${m.endpointName} → ${m.serverName}`,
          leading: (
            <div className="grid min-w-0 grid-cols-1 gap-1.5 sm:grid-cols-[minmax(0,184px)_56px_minmax(0,1fr)] sm:items-center">
              <div className="min-w-0">
                <MonitoringEntityCell
                  entity={{
                    id: m.endpointId,
                    slug: m.endpointSlug || m.endpointId,
                    name: m.endpointName,
                    icon: m.endpointId === "system" ? "system" : m.endpointIcon || "webhook",
                    to: `/mcp-endpoints?edit=${encodeURIComponent(m.endpointId)}`,
                  }}
                />
              </div>
              <div className="hidden items-center justify-center sm:flex" aria-hidden="true">
                <ArrowRight className="size-4 text-muted-foreground/75" />
              </div>
              <div className="min-w-0">
                <MonitoringEntityCell
                  entity={{
                    id: m.serverId,
                    slug: m.serverSlug || m.serverId,
                    name: m.serverName,
                    icon: m.serverIcon || "plug",
                    to: `/mcp-servers?edit=${encodeURIComponent(m.serverId)}`,
                  }}
                />
              </div>
            </div>
          ),
          subLabel: t("monitoring.mcp.perf.mappingSub", {
            rate: rate.toFixed(1),
            fallback: fallbackPart,
          }),
          value: m.calls,
          color: colors.entity(`${m.endpointId}/${m.serverId}`),
        };
      }),
    [fwd, colors, t],
  );

  const totalFwdCalls = fwd?.summary.totalCalls ?? 0;
  const fallbackCalls = fwd?.summary.fallbackCalls ?? 0;
  const fallbackRate = totalFwdCalls > 0 ? (fallbackCalls / totalFwdCalls) * 100 : 0;

  return (
    <div className="space-y-6">
      <div className="grid grid-cols-1 gap-4 sm:grid-cols-2 lg:grid-cols-4">
        <StatKpiCard
          loading={loading && !perf}
          title={t("monitoring.mcp.perf.kpiP50")}
          value={formatMs(avgP50)}
          subValue={t("monitoring.mcp.perf.kpiP50Sub", { overhead: avgOverhead.toFixed(1) })}
          helpText={t("monitoring.mcp.perf.kpiP50Help")}
          icon={<Timer className="size-4" />}
        />
        <StatKpiCard
          loading={loading && !perf}
          title={t("monitoring.mcp.perf.kpiP95")}
          value={formatMs(avgP95)}
          subValue={t("monitoring.mcp.perf.kpiP95Sub", { count: perf?.byServer.length ?? 0 })}
          tone={avgP95 > 1000 ? "amber" : "default"}
          helpText={t("monitoring.mcp.perf.kpiP95Help")}
          icon={<Activity className="size-4" />}
        />
        <StatKpiCard
          loading={loading && !fwd}
          title={t("monitoring.mcp.perf.kpiBindings")}
          value={(fwd?.summary.activeBindings ?? 0).toLocaleString()}
          subValue={t("monitoring.mcp.perf.kpiBindingsSub", {
            calls: formatCompactNumber(totalFwdCalls),
          })}
          helpText={t("monitoring.mcp.perf.kpiBindingsHelp")}
          icon={<GitCompareArrows className="size-4" />}
        />
        <StatKpiCard
          loading={loading && !fwd}
          title={t("monitoring.mcp.perf.kpiFallback")}
          value={fallbackCalls.toLocaleString()}
          subValue={t("monitoring.mcp.perf.kpiFallbackSub", { rate: fallbackRate.toFixed(2) })}
          tone={fallbackCalls > 0 ? "amber" : "green"}
          helpText={t("monitoring.mcp.perf.kpiFallbackHelp")}
          icon={<Network className="size-4" />}
        />
      </div>

      <SectionGroup
        title={t("monitoring.mcp.perf.secLatencyTitle")}
        subtitle={t("monitoring.mcp.perf.secLatencySub")}
        columns={2}
      >
        <ChartCard
          title={t("monitoring.mcp.perf.chartLatencyTitle")}
          helpText={t("monitoring.mcp.perf.chartLatencyDesc")}
          loading={loading && !perf}
          empty={!hasLatencyData}
        >
          <LineAreaChart
            data={latencyLinePoints}
            series={[
              {
                key: "p99",
                label: "P99",
                color: colors.token("rose"),
                dashed: true,
              },
              {
                key: "p95",
                label: t("monitoring.mcp.perf.seriesP95"),
                color: colors.token("amber"),
                dashed: true,
              },
              {
                key: "p90",
                label: "P90",
                color: colors.token("indigo"),
              },
              {
                key: "p50",
                label: t("monitoring.mcp.perf.seriesP50"),
                color: colors.token("teal"),
              },
              {
                key: "avg",
                label: t("monitoring.avg"),
                color: colors.token("blue"),
                area: true,
              },
            ]}
            formatValue={(v) => formatMs(v)}
            height={230}
            syncId="mcp-perf"
          />
        </ChartCard>

        <ChartCard
          title={t("monitoring.mcp.perf.chartOverheadTitle")}
          helpText={t("monitoring.mcp.perf.chartOverheadDesc")}
          loading={loading && !perf}
          empty={overheadPoints.length === 0}
        >
          <StackedBarChart
            data={overheadPoints}
            series={[
              {
                key: "gatewayOverhead",
                label: t("monitoring.mcp.perf.seriesGateway"),
                color: colors.token("indigo"),
              },
              {
                key: "sessionInit",
                label: t("monitoring.mcp.perf.seriesSessionInit"),
                color: colors.token("pink"),
              },
            ]}
            formatValue={(v) => formatMs(v)}
            height={230}
            syncId="mcp-perf"
          />
        </ChartCard>
      </SectionGroup>

      <SectionGroup
        title={t("monitoring.mcp.perf.secBenchTitle")}
        subtitle={t("monitoring.mcp.perf.secBenchSub")}
        columns={2}
      >
        <ChartCard
          title={t("monitoring.mcp.perf.chartServerLatencyTitle")}
          helpText={t("monitoring.mcp.perf.chartServerLatencyDesc")}
          loading={loading && !perf}
          empty={serverLatencyItems.length === 0}
        >
          <HorizontalBarChart
            items={serverLatencyItems}
            formatValue={(v) => formatMs(v)}
            showRank
          />
        </ChartCard>

        <ChartCard
          title={t("monitoring.mcp.perf.chartForwardingTitle")}
          helpText={t("monitoring.mcp.perf.chartForwardingDesc")}
          loading={loading && !fwd}
          empty={mappingBarItems.length === 0}
        >
          <HorizontalBarChart
            items={mappingBarItems}
            formatValue={(v) =>
              t("monitoring.mcp.callsUnit", {
                count: Math.round(v).toLocaleString() as never,
              })
            }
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
    serverSlug?: string;
    serverName: string;
    serverIcon?: string;
    toolName: string;
    errorLayer: string;
    count: number;
  }[];
}

function errorLayerTextClass(layer: string): string {
  if (layer === "transport") return "text-rose-600 dark:text-rose-400";
  if (layer === "jsonrpc") return "text-amber-600 dark:text-amber-400";
  return "text-violet-600 dark:text-violet-400";
}

function errorLayerDotClass(layer: string): string {
  if (layer === "transport") return "bg-rose-500";
  if (layer === "jsonrpc") return "bg-amber-500";
  return "bg-violet-500";
}

export function McpErrorsView({ queryParams }: { queryParams: MonitoringQueryParams }) {
  const { t } = useTranslation();
  const colors = useMonitoringColors();
  const [data, setData] = useState<McpErrorsResponse | null>(null);
  const [loading, setLoading] = useState(true);

  useEffect(() => {
    const controller = new AbortController();
    setLoading(true);
    void streamBatchRead(
      [{ id: "errors", op: "monitoring.mcp.errors", params: batchParams(queryParams) }],
      {
        signal: controller.signal,
        onItem: (item) => {
          if (item.status === 200) setData(item.body as McpErrorsResponse);
        },
        onDone: () => {
          if (!controller.signal.aborted) setLoading(false);
        },
      },
    ).catch(() => {
      if (!controller.signal.aborted) setLoading(false);
    });
    return () => { controller.abort(); };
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
          label: t("monitoring.mcp.errors.seriesL1"),
          subLabel: "Layer 1",
          value: transportErrors,
          color: colors.token("rose"),
        },
        {
          key: "jsonrpc",
          label: t("monitoring.mcp.errors.seriesL2"),
          subLabel: "Layer 2",
          value: rpcErrors,
          color: colors.token("amber"),
        },
        {
          key: "tool",
          label: t("monitoring.mcp.errors.seriesL3"),
          subLabel: "Layer 3",
          value: toolErrors,
          color: colors.token("violet"),
        },
      ].filter((s) => s.value > 0),
    [transportErrors, rpcErrors, toolErrors, colors, t],
  );

  const failingToolItems = useMemo(
    () =>
      (data?.topFailingTools ?? []).slice(0, 10).map((tool, i) => {
        const displayTool = tool.toolName || "(protocol)";
        const layerLabel =
          tool.errorLayer === "transport"
            ? t("monitoring.mcp.errorLayers.transport")
            : tool.errorLayer === "jsonrpc"
              ? t("monitoring.mcp.errorLayers.jsonrpc")
              : tool.errorLayer === "tool"
                ? t("monitoring.mcp.errorLayers.tool")
                : tool.errorLayer;
        return {
          key: `${tool.serverId}-${tool.toolName}-${tool.errorLayer}-${i}`,
          label: displayTool,
          leading: (
            <McpServerToolRow
              serverId={tool.serverId}
              serverSlug={tool.serverSlug}
              serverName={tool.serverName}
              serverIcon={tool.serverIcon}
              toolName={displayTool}
              toolSub={
                <span
                  className={cn(
                    "inline-flex items-center gap-1.5 text-[11px] font-medium",
                    errorLayerTextClass(tool.errorLayer),
                  )}
                >
                  <span
                    className={cn(
                      "size-1.5 shrink-0 rounded-full",
                      errorLayerDotClass(tool.errorLayer),
                    )}
                  />
                  <span>{layerLabel}</span>
                </span>
              }
            />
          ),
          value: tool.count,
          color:
            tool.errorLayer === "transport"
              ? colors.token("rose")
              : tool.errorLayer === "jsonrpc"
                ? colors.token("amber")
                : colors.token("violet"),
        };
      }),
    [data, colors, t],
  );

  return (
    <div className="space-y-6">
      <div className="grid grid-cols-1 gap-4 sm:grid-cols-2 lg:grid-cols-4">
        <StatKpiCard
          loading={loading && !data}
          title={t("monitoring.mcp.errors.kpiTotal")}
          value={totalErrors.toLocaleString()}
          tone={totalErrors > 0 ? "red" : "green"}
          subValue={t("monitoring.mcp.errors.kpiTotalSub")}
          helpText={t("monitoring.mcp.errors.kpiTotalHelp")}
          icon={<AlertTriangle className="size-4" />}
        />
        <StatKpiCard
          loading={loading && !data}
          title={t("monitoring.mcp.errors.kpiL1")}
          value={transportErrors.toLocaleString()}
          subValue={t("monitoring.mcp.errors.kpiL1Sub")}
          tone={transportErrors > 0 ? "red" : "default"}
          helpText={t("monitoring.mcp.errors.kpiL1Help")}
          icon={<ShieldAlert className="size-4" />}
        />
        <StatKpiCard
          loading={loading && !data}
          title={t("monitoring.mcp.errors.kpiL2")}
          value={rpcErrors.toLocaleString()}
          subValue={t("monitoring.mcp.errors.kpiL2Sub")}
          tone={rpcErrors > 0 ? "amber" : "default"}
          helpText={t("monitoring.mcp.errors.kpiL2Help")}
          icon={<XCircle className="size-4" />}
        />
        <StatKpiCard
          loading={loading && !data}
          title={t("monitoring.mcp.errors.kpiL3")}
          value={toolErrors.toLocaleString()}
          subValue={t("monitoring.mcp.errors.kpiL3Sub")}
          helpText={t("monitoring.mcp.errors.kpiL3Help")}
          icon={<Wrench className="size-4" />}
        />
      </div>

      <SectionGroup
        title={t("monitoring.mcp.errors.secTrendTitle")}
        subtitle={t("monitoring.mcp.errors.secTrendSub")}
      >
        <ChartCard
          title={t("monitoring.mcp.errors.chartTrendTitle")}
          helpText={t("monitoring.mcp.errors.chartTrendDesc")}
          fullWidth
          loading={loading && !data}
          empty={bucketPoints.length === 0 || totalErrors === 0}
        >
          <StackedBarChart
            data={bucketPoints}
            series={[
              {
                key: "transport",
                label: t("monitoring.mcp.errors.seriesL1"),
                color: colors.token("rose"),
              },
              {
                key: "jsonrpc",
                label: t("monitoring.mcp.errors.seriesL2"),
                color: colors.token("amber"),
              },
              {
                key: "tool",
                label: t("monitoring.mcp.errors.seriesL3"),
                color: colors.token("violet"),
              },
            ]}
            allowDecimals={false}
            formatValue={(v) =>
              t("monitoring.mcp.callsUnit", {
                count: Math.round(v).toLocaleString() as never,
              })
            }
            height={230}
          />
        </ChartCard>
      </SectionGroup>

      <SectionGroup
        title={t("monitoring.mcp.errors.secTopTitle")}
        subtitle={t("monitoring.mcp.errors.secTopSub")}
        columns={2}
      >
        <ChartCard
          title={t("monitoring.mcp.errors.chartDonutTitle")}
          helpText={t("monitoring.mcp.errors.chartDonutDesc")}
          loading={loading && !data}
          empty={layerSlices.length === 0}
        >
          <DonutChart
            slices={layerSlices}
            centerLabel={t("monitoring.mcp.errors.centerErrors")}
            formatValue={(v) =>
              t("monitoring.mcp.callsUnit", {
                count: Math.round(v).toLocaleString() as never,
              })
            }
          />
        </ChartCard>

        <ChartCard
          title={t("monitoring.mcp.errors.chartTopTitle")}
          helpText={t("monitoring.mcp.errors.chartTopDesc")}
          loading={loading && !data}
          empty={failingToolItems.length === 0}
        >
          <HorizontalBarChart
            items={failingToolItems}
            formatValue={(v) =>
              t("monitoring.mcp.callsUnit", {
                count: Math.round(v).toLocaleString() as never,
              })
            }
            showRank
            showShare
          />
        </ChartCard>
      </SectionGroup>
    </div>
  );
}

interface McpCostResponse {
  summary: { totalAmount: number | null };
  currency: string | null;
  fxComplete: boolean;
  fxMissing: { currency: string; amount: number }[];
  currencyTotals: { currency: string; amount: number }[];
  buckets: { label: string; currency: string; amount: number }[];
  byEndpoint: {
    endpointId: string;
    endpointSlug?: string;
    endpointName: string;
    endpointIcon?: string;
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
    serverSlug?: string;
    serverName: string;
    serverIcon?: string;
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
  const { t } = useTranslation();
  const colors = useMonitoringColors();
  const [cost, setCost] = useState<McpCostResponse | null>(null);
  const [sessions, setSessions] = useState<McpSessionsResponse | null>(null);
  const [loading, setLoading] = useState(true);
  const [refreshVersion, setRefreshVersion] = useState(0);
  const { onEvent } = useRealtime();

  useEffect(() => onEvent("billing.fx_updated", () => { setRefreshVersion((version) => version + 1); }), [onEvent]);
  useEffect(() => {
    const controller = new AbortController();
    setLoading(true);
    void streamBatchRead(
      [
        { id: "cost", op: "monitoring.mcp.cost", params: batchParams(queryParams) },
        { id: "sessions", op: "monitoring.mcp.sessions", params: batchParams(queryParams) },
      ],
      {
        signal: controller.signal,
        onItem: (item) => {
          if (item.status !== 200) return;
          if (item.id === "cost") setCost(item.body as McpCostResponse);
          if (item.id === "sessions") setSessions(item.body as McpSessionsResponse);
        },
        onDone: () => {
          if (!controller.signal.aborted) setLoading(false);
        },
      },
    ).catch(() => {
      if (!controller.signal.aborted) setLoading(false);
    });
    return () => { controller.abort(); };
  }, [queryParams, refreshVersion]);

  const primaryCurrency = cost?.currency ?? "";
  const flag = currencyFlag(primaryCurrency);
  const totalAmount = cost?.summary.totalAmount ?? 0;
  const hasTotal = cost?.summary.totalAmount != null;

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
        leading: (
          <MonitoringEntityCell
            entity={{
              id: e.endpointId,
              slug: e.endpointSlug || e.endpointId,
              name: e.endpointName,
              icon: e.endpointId === "system" ? "system" : e.endpointIcon || "webhook",
              to: `/mcp-endpoints?edit=${encodeURIComponent(e.endpointId)}`,
            }}
          />
        ),
        subLabel: e.currency,
        value: e.amount,
        color: colors.entity(e.endpointId),
      })),
    [cost, colors],
  );

  const capabilities = sessions?.capabilities ?? [];

  return (
    <div className="space-y-6">
      {cost && !cost.fxComplete ? (
        <div role="alert" className="rounded-lg border border-amber-500/30 bg-amber-500/10 px-4 py-3 text-sm text-amber-700 dark:text-amber-300">
          {t("monitoring.fx.partialCost", { amounts: cost.fxMissing.map((item) => formatMoney(item.amount, item.currency)).join(" · ") || "—" })}
        </div>
      ) : null}
      <div className="grid grid-cols-1 gap-4 sm:grid-cols-2 lg:grid-cols-4">
        <StatKpiCard
          loading={loading && !cost}
          title={t("monitoring.mcp.cost.kpiTotal")}
          prefix={
            <span className="inline-flex items-center gap-1 text-base font-semibold text-muted-foreground">
              {flag ? <span aria-hidden="true">{flag}</span> : null}
              <span className="mono">{primaryCurrency}</span>
            </span>
          }
          value={primaryCurrency && hasTotal ? totalAmount.toFixed(2) : "—"}
          exactValue={primaryCurrency && hasTotal ? formatMoney(totalAmount, primaryCurrency) : undefined}
          subValue={cost?.currencyTotals.length ? cost.currencyTotals.map((item) => formatMoney(item.amount, item.currency)).join(" · ") : t("monitoring.mcp.cost.kpiTotalSub")}
          helpText={t("monitoring.mcp.cost.kpiTotalHelp")}
          icon={<Coins className="size-4" />}
        />
        <StatKpiCard
          loading={loading && !sessions}
          title={t("monitoring.mcp.cost.kpiInflight")}
          value={(sessions?.summary.activeInflight ?? 0).toLocaleString()}
          subValue={t("monitoring.mcp.cost.kpiInflightSub")}
          helpText={t("monitoring.mcp.cost.kpiInflightHelp")}
          icon={<Network className="size-4" />}
        />
        <StatKpiCard
          loading={loading && !sessions}
          title={t("monitoring.mcp.cost.kpiTopology")}
          value={((sessions?.summary.totalServers ?? 0) + (sessions?.summary.totalEndpoints ?? 0)).toLocaleString()}
          splitItems={[
            {
              label: t("monitoring.mcp.cost.kpiServers"),
              value: String(sessions?.summary.totalServers ?? 0),
            },
            {
              label: t("monitoring.mcp.cost.kpiEndpoints"),
              value: String(sessions?.summary.totalEndpoints ?? 0),
            },
          ]}
          helpText={t("monitoring.mcp.cost.kpiTopologyHelp")}
          icon={<Plug className="size-4" />}
        />
        <StatKpiCard
          loading={loading && !sessions}
          title={t("monitoring.mcp.cost.kpiCapabilities")}
          value={(sessions?.summary.cachedCapabilities ?? 0).toLocaleString()}
          subValue={t("monitoring.mcp.cost.kpiCapabilitiesSub", {
            tools: capabilities.reduce((acc, cap) => acc + cap.toolCount, 0),
          })}
          helpText={t("monitoring.mcp.cost.kpiCapabilitiesHelp")}
          icon={<Timer className="size-4" />}
        />
      </div>

      <SectionGroup
        title={t("monitoring.mcp.cost.secCostTitle")}
        subtitle={t("monitoring.mcp.cost.secCostSub")}
        columns={2}
      >
        <ChartCard
          title={t("monitoring.mcp.cost.chartCostTitle")}
          helpText={t("monitoring.mcp.cost.chartCostDesc", { currency: primaryCurrency })}
          loading={loading && !cost}
          empty={costBucketPoints.length === 0 || totalAmount <= 0}
        >
          <StackedBarChart
            data={costBucketPoints}
            series={[
              {
                key: "cost",
                label: t("monitoring.mcp.cost.seriesCost"),
                color: colors.token("emerald"),
              },
            ]}
            formatValue={(v) => formatMoney(v, primaryCurrency)}
            height={230}
          />
        </ChartCard>

        <ChartCard
          title={t("monitoring.mcp.cost.chartByEndpointTitle")}
          helpText={t("monitoring.mcp.cost.chartByEndpointDesc")}
          loading={loading && !cost}
          empty={endpointCostItems.length === 0}
        >
          <HorizontalBarChart
            items={endpointCostItems}
            formatValue={(v) => formatMoney(v, primaryCurrency)}
            showRank
            showShare
          />
        </ChartCard>
      </SectionGroup>
    </div>
  );
}
