import { useEffect, useMemo, useState } from "react";
import { useTranslation } from "react-i18next";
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
  const { t } = useTranslation();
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
      (data?.topTools ?? []).slice(0, 10).map((tool, i) => ({
        key: `${tool.serverId}-${tool.toolName}-${i}`,
        label: tool.toolName || "(protocol)",
        subLabel: t("monitoring.mcp.usage.avgResponseSub", {
          server: tool.serverName,
          bytes: formatBytes(tool.avgResponseBytes),
        }),
        value: tool.count,
        color: colors.entity(tool.serverId),
      })),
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
      >
        <ChartCard
          title={t("monitoring.mcp.usage.chartTrendTitle")}
          description={t("monitoring.mcp.usage.chartTrendDesc")}
          span={2}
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
          description={t("monitoring.mcp.usage.chartTransportDesc")}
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
      >
        <ChartCard
          title={t("monitoring.mcp.usage.chartTopToolsTitle")}
          description={t("monitoring.mcp.usage.chartTopToolsDesc")}
          span={2}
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
          description={t("monitoring.mcp.usage.chartMethodsDesc")}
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
  const { t } = useTranslation();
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
        subLabel: t("monitoring.mcp.callsUnit", { count: s.calls.toLocaleString() as never }),
        x: s.p50Ms,
        y: s.p95Ms,
        size: s.calls,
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
          subLabel: t("monitoring.mcp.perf.mappingSub", {
            rate: rate.toFixed(1),
            fallback: fallbackPart,
          }),
          value: m.calls,
          color: colors.entity(m.endpointId),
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
      >
        <ChartCard
          title={t("monitoring.mcp.perf.chartLatencyTitle")}
          description={t("monitoring.mcp.perf.chartLatencyDesc")}
          span={2}
          loading={loading && !perf}
          empty={latencyLinePoints.length === 0}
        >
          <LineAreaChart
            data={latencyLinePoints}
            series={[
              {
                key: "p50",
                label: t("monitoring.mcp.perf.seriesP50"),
                color: colors.token("teal"),
                area: true,
              },
              {
                key: "p95",
                label: t("monitoring.mcp.perf.seriesP95"),
                color: colors.token("amber"),
                dashed: true,
              },
            ]}
            formatValue={(v) => formatMs(v)}
            height={230}
            syncId="mcp-perf"
          />
        </ChartCard>

        <ChartCard
          title={t("monitoring.mcp.perf.chartOverheadTitle")}
          description={t("monitoring.mcp.perf.chartOverheadDesc")}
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
          title={t("monitoring.mcp.perf.chartScatterTitle")}
          description={t("monitoring.mcp.perf.chartScatterDesc")}
          loading={loading && !perf}
          empty={serverScatterPoints.length === 0}
        >
          <ScatterChart
            points={serverScatterPoints}
            xLabel={t("monitoring.mcp.perf.xLabel")}
            yLabel={t("monitoring.mcp.perf.yLabel")}
            formatX={(v) => formatMs(v)}
            formatY={(v) => formatMs(v)}
            formatSize={(v) =>
              t("monitoring.mcp.callsUnit", {
                count: Math.round(v).toLocaleString() as never,
              })
            }
            height={250}
          />
        </ChartCard>

        <ChartCard
          title={t("monitoring.mcp.perf.chartForwardingTitle")}
          description={t("monitoring.mcp.perf.chartForwardingDesc")}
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
    serverName: string;
    toolName: string;
    errorLayer: string;
    count: number;
  }[];
}

export function McpErrorsView({ queryParams }: { queryParams: MonitoringQueryParams }) {
  const { t } = useTranslation();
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
      (data?.topFailingTools ?? []).slice(0, 10).map((tool, i) => ({
        key: `${tool.serverId}-${tool.toolName}-${tool.errorLayer}-${i}`,
        label: tool.toolName || "(protocol)",
        subLabel: `${tool.serverName} · ${
          tool.errorLayer === "transport"
            ? t("monitoring.mcp.errorLayers.transport")
            : tool.errorLayer === "jsonrpc"
              ? t("monitoring.mcp.errorLayers.jsonrpc")
              : tool.errorLayer === "tool"
                ? t("monitoring.mcp.errorLayers.tool")
                : tool.errorLayer
        }`,
        value: tool.count,
        color:
          tool.errorLayer === "transport"
            ? colors.token("rose")
            : tool.errorLayer === "jsonrpc"
              ? colors.token("amber")
              : colors.token("violet"),
      })),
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
          icon={<AlertTriangle className="size-4" />}
        />
        <StatKpiCard
          loading={loading && !data}
          title={t("monitoring.mcp.errors.kpiL1")}
          value={transportErrors.toLocaleString()}
          subValue={t("monitoring.mcp.errors.kpiL1Sub")}
          tone={transportErrors > 0 ? "red" : "default"}
          icon={<ShieldAlert className="size-4" />}
        />
        <StatKpiCard
          loading={loading && !data}
          title={t("monitoring.mcp.errors.kpiL2")}
          value={rpcErrors.toLocaleString()}
          subValue={t("monitoring.mcp.errors.kpiL2Sub")}
          tone={rpcErrors > 0 ? "amber" : "default"}
          icon={<XCircle className="size-4" />}
        />
        <StatKpiCard
          loading={loading && !data}
          title={t("monitoring.mcp.errors.kpiL3")}
          value={toolErrors.toLocaleString()}
          subValue={t("monitoring.mcp.errors.kpiL3Sub")}
          icon={<Wrench className="size-4" />}
        />
      </div>

      <SectionGroup
        title={t("monitoring.mcp.errors.secTrendTitle")}
        subtitle={t("monitoring.mcp.errors.secTrendSub")}
      >
        <ChartCard
          title={t("monitoring.mcp.errors.chartTrendTitle")}
          description={t("monitoring.mcp.errors.chartTrendDesc")}
          span={2}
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
            formatValue={(v) =>
              t("monitoring.mcp.callsUnit", {
                count: Math.round(v).toLocaleString() as never,
              })
            }
            height={230}
          />
        </ChartCard>

        <ChartCard
          title={t("monitoring.mcp.errors.chartDonutTitle")}
          description={t("monitoring.mcp.errors.chartDonutDesc")}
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
      </SectionGroup>

      <SectionGroup
        title={t("monitoring.mcp.errors.secTopTitle")}
        subtitle={t("monitoring.mcp.errors.secTopSub")}
      >
        <ChartCard
          title={t("monitoring.mcp.errors.chartTopTitle")}
          description={t("monitoring.mcp.errors.chartTopDesc")}
          fullWidth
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
  const { t } = useTranslation();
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
          title={t("monitoring.mcp.cost.kpiTotal")}
          value={`${primaryCurrency} ${totalAmount.toFixed(2)}`}
          subValue={t("monitoring.mcp.cost.kpiTotalSub")}
          helpText={t("monitoring.mcp.cost.kpiTotalHelp")}
          icon={<Coins className="size-4" />}
        />
        <StatKpiCard
          loading={loading && !sessions}
          title={t("monitoring.mcp.cost.kpiInflight")}
          value={(sessions?.summary.activeInflight ?? 0).toLocaleString()}
          subValue={t("monitoring.mcp.cost.kpiInflightSub")}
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
          icon={<Plug className="size-4" />}
        />
        <StatKpiCard
          loading={loading && !sessions}
          title={t("monitoring.mcp.cost.kpiCapabilities")}
          value={(sessions?.summary.cachedCapabilities ?? 0).toLocaleString()}
          subValue={t("monitoring.mcp.cost.kpiCapabilitiesSub", {
            tools: capabilities.reduce((acc, cap) => acc + cap.toolCount, 0),
          })}
          icon={<Timer className="size-4" />}
        />
      </div>

      <SectionGroup
        title={t("monitoring.mcp.cost.secCostTitle")}
        subtitle={t("monitoring.mcp.cost.secCostSub")}
      >
        <ChartCard
          title={t("monitoring.mcp.cost.chartCostTitle")}
          description={t("monitoring.mcp.cost.chartCostDesc", { currency: primaryCurrency })}
          span={2}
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
            formatValue={(v) => `${primaryCurrency} ${v.toFixed(3)}`}
            height={230}
          />
        </ChartCard>

        <ChartCard
          title={t("monitoring.mcp.cost.chartByEndpointTitle")}
          description={t("monitoring.mcp.cost.chartByEndpointDesc")}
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
        title={t("monitoring.mcp.cost.secCapTitle")}
        subtitle={t("monitoring.mcp.cost.secCapSub")}
      >
        <ChartCard
          title={t("monitoring.mcp.cost.chartCapTitle")}
          description={t("monitoring.mcp.cost.chartCapDesc")}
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
                      {t("monitoring.mcp.cost.capMeta", {
                        id: cap.serverId,
                        protocol:
                          cap.protocolVersion ?? t("monitoring.mcp.cost.protocolUnnegotiated"),
                        time: formatShortDateTime(cap.syncedAt),
                      })}
                    </div>
                  </div>
                </div>
                <div className="flex shrink-0 items-center gap-2.5">
                  <Badge variant="secondary" className="mono text-xs">
                    <Wrench className="mr-1 size-3" />
                    {t("monitoring.mcp.cost.toolsBadge", { count: cap.toolCount })}
                  </Badge>
                  <Badge
                    variant={cap.lastError ? "destructive" : "outline"}
                    className={cn(
                      "text-xs",
                      !cap.lastError && "text-emerald-600 dark:text-emerald-400",
                    )}
                  >
                    {cap.lastError
                      ? t("monitoring.mcp.cost.syncError")
                      : t("monitoring.mcp.cost.syncReady")}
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
