import { Activity, ArrowDownToLine, ArrowUpFromLine, Cpu, HardDrive, Layers } from "lucide-react";
import { useTranslation } from "react-i18next";
import { formatBps, formatBytes, formatCompactNumber, formatMs, formatUptime } from "../../api";
import { useMonitoringColors } from "../../palette";
import type { HttpChannelRow, RuntimeMonitoringResponse } from "../../types";
import { ChartCard } from "../chart-card";
import { HorizontalBarChart } from "../charts/horizontal-bar-chart";
import { LineAreaChart } from "../charts/line-area-chart";
import { StackedBarChart } from "../charts/stacked-bar-chart";
import { SectionGroup } from "../section-group";
import { StatKpiCard } from "../stat-kpi-card";

interface RuntimeViewProps {
  data: RuntimeMonitoringResponse | null;
  loading: boolean;
}

const SYNC_ID = "monitoring-runtime";

function parseChannelDisplay(label: string, key: string): { title: string; route: string } {
  const match = /^(.+?)\s*\(([^)]+)\)\s*$/.exec(label);
  if (match?.[1] && match[2]) {
    return { title: match[1].trim(), route: match[2].trim() };
  }
  return { title: label, route: key };
}

function ChannelCell({ channel }: { channel: HttpChannelRow }) {
  const { title, route } = parseChannelDisplay(channel.label, channel.key);
  return (
    <div className="flex min-w-0 flex-col justify-center gap-0.5">
      <div className="truncate text-xs font-semibold text-foreground" title={title}>
        {title}
      </div>
      <div className="mono truncate text-[11px] text-muted-foreground" title={route}>
        {route}
      </div>
    </div>
  );
}

export function RuntimeView({ data, loading }: RuntimeViewProps) {
  const { t } = useTranslation();
  const colors = useMonitoringColors();

  const snap = data?.snapshot;
  const samples = data?.samples ?? [];
  const channels = data?.channels ?? [];
  const hasSamples = samples.some(
    (s) =>
      s.hasData !== false &&
      (s.rssMb > 0 ||
      s.peakRssMb > 0 ||
      s.cpuPercent > 0 ||
      s.inboundRps > 0 ||
      s.outboundRps > 0 ||
      s.inbound2xx + s.inbound3xx + s.inbound4xx + s.inbound5xx > 0 ||
      s.outbound2xx + s.outbound429 + s.outboundErr + s.outboundConnErr + s.outboundSseInterrupted > 0 ||
      s.logPersistedRps > 0 ||
      s.scriptCallsRps > 0),
  );

  const rssSub = snap?.cgroupLimitBytes
    ? t("monitoring.runtime.kpi.cgroupSub", {
        limit: formatBytes(snap.cgroupLimitBytes),
        pct: (((snap.cgroupMemoryBytes ?? snap.rssBytes) * 100) / snap.cgroupLimitBytes).toFixed(1),
      })
    : t("monitoring.runtime.kpi.rssPeakSub", {
        peak: formatBytes(snap?.peakRssBytes ?? 0),
        total: formatBytes(snap?.systemTotalBytes ?? 0),
      });

  return (
    <div className="space-y-6">
      <div className="grid grid-cols-1 gap-4 sm:grid-cols-2 lg:grid-cols-3">
        <StatKpiCard
          loading={loading}
          title={t("monitoring.runtime.kpi.memory")}
          value={formatBytes(snap?.rssBytes ?? 0)}
          subValue={rssSub}
          helpText={t("monitoring.runtime.kpi.memoryHelp")}
          icon={<HardDrive className="size-4" />}
        />
        <StatKpiCard
          loading={loading}
          title={t("monitoring.runtime.kpi.uptime")}
          value={formatUptime(snap?.uptimeSecs ?? 0)}
          splitItems={[
            { label: "CPU", value: `${(snap?.cpuPercent ?? 0).toFixed(1)}%` },
            { label: "Rev", value: String(snap?.catalogRevision ?? 0) },
            ...(snap?.openFds !== null && snap?.openFds !== undefined
              ? [{ label: "FD", value: String(snap.openFds) }]
              : []),
          ]}
          helpText={t("monitoring.runtime.kpi.uptimeHelp")}
          icon={<Cpu className="size-4" />}
        />
        <StatKpiCard
          loading={loading}
          title={t("monitoring.runtime.kpi.concurrency")}
          value={`${snap?.inboundInflight ?? 0} / ${snap?.activeSseStreams ?? 0}`}
          splitItems={[
            { label: t("monitoring.runtime.kpi.outboundInflight"), value: String(snap?.outboundInflight ?? 0) },
            { label: "WS", value: String(snap?.activeWsConnections ?? 0) },
          ]}
          helpText={t("monitoring.runtime.kpi.concurrencyHelp")}
          icon={<Activity className="size-4" />}
        />
        <StatKpiCard
          loading={loading}
          title={t("monitoring.runtime.kpi.inboundRps")}
          value={(snap?.currentInboundRps ?? 0).toFixed(2)}
          unit="req/s"
          splitItems={[
            { label: "RX", value: formatBps(snap?.currentInboundRxBps ?? 0) },
            { label: "TX", value: formatBps(snap?.currentInboundTxBps ?? 0) },
          ]}
          helpText={t("monitoring.runtime.kpi.inboundRpsHelp")}
          icon={<ArrowDownToLine className="size-4" />}
        />
        <StatKpiCard
          loading={loading}
          title={t("monitoring.runtime.kpi.outboundRps")}
          value={(snap?.currentOutboundRps ?? 0).toFixed(2)}
          unit="req/s"
          splitItems={[
            { label: "TX", value: formatBps(snap?.currentOutboundTxBps ?? 0) },
            { label: "RX", value: formatBps(snap?.currentOutboundRxBps ?? 0) },
          ]}
          helpText={t("monitoring.runtime.kpi.outboundRpsHelp")}
          icon={<ArrowUpFromLine className="size-4" />}
        />
        <StatKpiCard
          loading={loading}
          title={t("monitoring.runtime.kpi.runtimeEnv")}
          value={snap?.os ?? "—"}
          splitItems={[
            {
              label: t("monitoring.runtime.kpi.threads"),
              value: snap?.threads !== null && snap?.threads !== undefined ? String(snap.threads) : "—",
            },
            {
              label: t("monitoring.runtime.kpi.cacheSamples"),
              value: formatCompactNumber(snap?.metricsCacheSamples ?? 0),
            },
          ]}
          helpText={t("monitoring.runtime.kpi.runtimeEnvHelp")}
          icon={<Layers className="size-4" />}
        />
      </div>

      <SectionGroup
        title={t("monitoring.runtime.sections.systemTitle")}
        subtitle={t("monitoring.runtime.sections.systemSub")}
        columns={3}
      >
        <ChartCard
          title={t("monitoring.runtime.charts.memoryTrend")}
          helpText={t("monitoring.runtime.charts.memoryTrendHelp")}
          loading={loading}
          empty={!hasSamples}
        >
          <LineAreaChart
            syncId={SYNC_ID}
            data={samples.map((s) => ({
              label: s.label,
              values: s.hasData !== false
                ? {
                    rss: s.rssMb,
                    peak: s.peakRssMb,
                    ...(s.cgroupMb !== null ? { cgroup: s.cgroupMb } : {}),
                  }
                : {},
            }))}
            series={[
              { key: "rss", label: "VmRSS (MB)", color: colors.token("blue"), area: true },
              { key: "peak", label: "Peak RSS (MB)", color: colors.token("amber"), dashed: true },
              ...(samples.some((s) => s.cgroupMb !== null)
                ? [{ key: "cgroup", label: "Cgroup (MB)", color: colors.token("teal") }]
                : []),
            ]}
            formatValue={(v) => `${v.toFixed(1)} MB`}
          />
        </ChartCard>

        <ChartCard
          title={t("monitoring.runtime.charts.cpuTrend")}
          loading={loading}
          empty={!hasSamples}
        >
          <LineAreaChart
            syncId={SYNC_ID}
            yDomain={[0, 100]}
            data={samples.map((s) => ({
              label: s.label,
              values: s.hasData !== false ? { cpu: s.cpuPercent } : {},
            }))}
            series={[{ key: "cpu", label: "CPU %", color: colors.token("indigo"), area: true }]}
            formatValue={(v) => `${v.toFixed(1)}%`}
          />
        </ChartCard>

        <ChartCard
          title={t("monitoring.runtime.charts.concurrencyTrend")}
          helpText={t("monitoring.runtime.charts.concurrencyTrendHelp")}
          loading={loading}
          empty={!hasSamples}
        >
          <LineAreaChart
            syncId={SYNC_ID}
            data={samples.map((s) => ({
              label: s.label,
              values: s.hasData !== false
                ? {
                    inFlight: s.inboundInflight,
                    sse: s.activeSseStreams,
                    outFlight: s.outboundInflight,
                  }
                : {},
            }))}
            series={[
              { key: "inFlight", label: t("monitoring.runtime.series.inFlight"), color: colors.token("blue"), area: true },
              { key: "sse", label: t("monitoring.runtime.series.activeSse"), color: colors.token("emerald") },
              { key: "outFlight", label: t("monitoring.runtime.series.outFlight"), color: colors.token("amber") },
            ]}
            formatValue={formatCompactNumber}
          />
        </ChartCard>
      </SectionGroup>

      <SectionGroup
        title={t("monitoring.runtime.sections.inboundTitle")}
        subtitle={t("monitoring.runtime.sections.inboundSub")}
        columns={3}
      >
        <ChartCard
          title={t("monitoring.runtime.charts.inboundRps")}
          helpText={t("monitoring.runtime.charts.inboundRpsHelp")}
          loading={loading}
          empty={!hasSamples}
        >
          <LineAreaChart
            syncId={SYNC_ID}
            data={samples.map((s) => ({
              label: s.label,
              values: s.hasData !== false
                ? {
                    proxy: s.inboundProxyRps,
                    api: s.inboundApiRps,
                    other: s.inboundOtherRps,
                  }
                : {},
            }))}
            series={[
              { key: "proxy", label: t("monitoring.runtime.series.proxy"), color: colors.token("blue"), area: true },
              { key: "api", label: t("monitoring.runtime.series.consoleApi"), color: colors.token("teal") },
              { key: "other", label: t("monitoring.runtime.series.other"), color: colors.token("neutral") },
            ]}
            formatValue={(v) => `${v.toFixed(2)}/s`}
            showTotalInTooltip
          />
        </ChartCard>

        <ChartCard
          title={t("monitoring.runtime.charts.inboundBytes")}
          helpText={t("monitoring.runtime.charts.inboundBytesHelp")}
          loading={loading}
          empty={!hasSamples}
        >
          <LineAreaChart
            syncId={SYNC_ID}
            data={samples.map((s) => ({
              label: s.label,
              values: s.hasData !== false ? { rx: s.inboundRxBps, tx: s.inboundTxBps } : {},
            }))}
            series={[
              { key: "tx", label: "TX", color: colors.token("blue"), area: true },
              { key: "rx", label: "RX", color: colors.token("teal") },
            ]}
            formatValue={formatBps}
          />
        </ChartCard>

        <ChartCard
          title={t("monitoring.runtime.charts.inboundStatus")}
          loading={loading}
          empty={!hasSamples}
        >
          <StackedBarChart
            syncId={SYNC_ID}
            data={samples.map((s) => ({
              label: s.label,
              values: {
                s2xx: s.inbound2xx,
                s3xx: s.inbound3xx,
                s4xx: s.inbound4xx,
                s5xx: s.inbound5xx,
              },
            }))}
            series={[
              { key: "s2xx", label: "2xx", color: colors.token("emerald") },
              { key: "s3xx", label: "3xx", color: colors.token("sky") },
              { key: "s4xx", label: "4xx", color: colors.token("amber") },
              { key: "s5xx", label: "5xx", color: colors.token("rose") },
            ]}
            formatValue={formatCompactNumber}
          />
        </ChartCard>
      </SectionGroup>

      <SectionGroup
        title={t("monitoring.runtime.sections.outboundTitle")}
        subtitle={t("monitoring.runtime.sections.outboundSub")}
        columns={3}
      >
        <ChartCard
          title={t("monitoring.runtime.charts.outboundRps")}
          loading={loading}
          empty={!hasSamples}
        >
          <LineAreaChart
            syncId={SYNC_ID}
            data={samples.map((s) => ({
              label: s.label,
              values: s.hasData !== false ? { rps: s.outboundRps } : {},
            }))}
            series={[{ key: "rps", label: "Outbound RPS", color: colors.token("indigo"), area: true }]}
            formatValue={(v) => `${v.toFixed(2)}/s`}
          />
        </ChartCard>

        <ChartCard
          title={t("monitoring.runtime.charts.outboundBytes")}
          helpText={t("monitoring.runtime.charts.outboundBytesHelp")}
          loading={loading}
          empty={!hasSamples}
        >
          <LineAreaChart
            syncId={SYNC_ID}
            data={samples.map((s) => ({
              label: s.label,
              values: s.hasData !== false ? { tx: s.outboundTxBps, rx: s.outboundRxBps } : {},
            }))}
            series={[
              { key: "rx", label: "RX", color: colors.token("emerald"), area: true },
              { key: "tx", label: "TX", color: colors.token("amber") },
            ]}
            formatValue={formatBps}
          />
        </ChartCard>

        <ChartCard
          title={t("monitoring.runtime.charts.outboundHealth")}
          helpText={t("monitoring.runtime.charts.outboundHealthHelp")}
          loading={loading}
          empty={!hasSamples}
        >
          <StackedBarChart
            syncId={SYNC_ID}
            data={samples.map((s) => ({
              label: s.label,
              values: {
                s2xx: s.outbound2xx,
                s429: s.outbound429,
                err: s.outboundErr,
                conn: s.outboundConnErr,
                sseInt: s.outboundSseInterrupted,
              },
            }))}
            series={[
              { key: "s2xx", label: "2xx", color: colors.token("emerald") },
              { key: "s429", label: "429", color: colors.token("amber") },
              { key: "err", label: "4xx/5xx", color: colors.token("rose") },
              { key: "conn", label: t("monitoring.runtime.series.connErr"), color: colors.token("pink") },
              { key: "sseInt", label: t("monitoring.runtime.series.sseInt"), color: colors.token("indigo") },
            ]}
            formatValue={formatCompactNumber}
          />
        </ChartCard>
      </SectionGroup>

      <SectionGroup
        title={t("monitoring.runtime.sections.channelsTitle")}
        subtitle={t("monitoring.runtime.sections.channelsSub")}
        columns={3}
      >
        <ChartCard
          title={t("monitoring.runtime.charts.channelRequests")}
          helpText={t("monitoring.runtime.charts.channelRequestsHelp")}
          loading={loading}
          empty={channels.every((c) => c.totalRequests === 0)}
        >
          <HorizontalBarChart
            showRank
            showShare
            items={[...channels]
              .filter((c) => c.totalRequests > 0)
              .sort((a, b) => b.totalRequests - a.totalRequests)
              .map((c) => ({
                key: `${c.direction}-${c.key}`,
                label: c.label,
                leading: <ChannelCell channel={c} />,
                value: c.totalRequests,
                subLabel: `2xx ${formatCompactNumber(c.s2xx)}`,
                color: c.direction === "inbound" ? colors.token("blue") : colors.token("teal"),
              }))}
            formatValue={formatCompactNumber}
          />
        </ChartCard>

        <ChartCard
          title={t("monitoring.runtime.charts.channelBandwidth")}
          helpText={t("monitoring.runtime.charts.channelBandwidthHelp")}
          loading={loading}
          empty={channels.every((c) => c.rxBytes + c.txBytes === 0)}
        >
          <HorizontalBarChart
            showRank
            showShare
            items={[...channels]
              .filter((c) => c.rxBytes + c.txBytes > 0)
              .sort((a, b) => b.rxBytes + b.txBytes - (a.rxBytes + a.txBytes))
              .map((c) => ({
                key: `${c.direction}-${c.key}`,
                label: c.label,
                leading: <ChannelCell channel={c} />,
                value: c.rxBytes + c.txBytes,
                subLabel: `RX ${formatBytes(c.rxBytes)} · TX ${formatBytes(c.txBytes)}`,
                color: c.direction === "inbound" ? colors.token("indigo") : colors.token("amber"),
              }))}
            formatValue={formatBytes}
          />
        </ChartCard>

        <ChartCard
          title={t("monitoring.runtime.charts.channelLatency")}
          helpText={t("monitoring.runtime.charts.channelLatencyHelp")}
          loading={loading}
          empty={channels.every((c) => c.avgDurationMs <= 0)}
        >
          <HorizontalBarChart
            showRank
            items={[...channels]
              .filter((c) => c.avgDurationMs > 0)
              .sort((a, b) => b.avgDurationMs - a.avgDurationMs)
              .map((c) => ({
                key: `${c.direction}-${c.key}`,
                label: c.label,
                leading: <ChannelCell channel={c} />,
                value: c.avgDurationMs,
                subLabel: `${formatCompactNumber(c.totalRequests)} req`,
                color: c.direction === "inbound" ? colors.token("sky") : colors.token("amber"),
              }))}
            formatValue={formatMs}
          />
        </ChartCard>
      </SectionGroup>

      <SectionGroup
        title={t("monitoring.runtime.sections.engineTitle")}
        subtitle={t("monitoring.runtime.sections.engineSub")}
        columns={2}
      >
        <ChartCard
          title={t("monitoring.runtime.charts.stageLatency")}
          helpText={t("monitoring.runtime.charts.stageLatencyHelp")}
          loading={loading}
          empty={!hasSamples}
        >
          <LineAreaChart
            syncId={SYNC_ID}
            data={samples.map((s) => ({
              label: s.label,
              values: s.hasData !== false ? { routing: s.avgRoutingMs, prep: s.avgPrepMs } : {},
            }))}
            series={[
              { key: "routing", label: t("monitoring.performance.series.routing"), color: colors.token("indigo"), area: true },
              { key: "prep", label: t("monitoring.performance.series.prep"), color: colors.token("sky") },
            ]}
            formatValue={formatMs}
          />
        </ChartCard>

        <ChartCard
          title={t("monitoring.runtime.charts.logAndScript")}
          helpText={t("monitoring.runtime.charts.logAndScriptHelp")}
          loading={loading}
          empty={!hasSamples}
        >
          <LineAreaChart
            syncId={SYNC_ID}
            data={samples.map((s) => ({
              label: s.label,
              values: s.hasData !== false
                ? {
                    logPersisted: s.logPersistedRps,
                    scriptCalls: s.scriptCallsRps,
                  }
                : {},
            }))}
            series={[
              {
                key: "logPersisted",
                label: t("monitoring.runtime.series.logPersisted"),
                color: colors.token("emerald"),
                area: true,
              },
              {
                key: "scriptCalls",
                label: t("monitoring.runtime.series.scriptCalls"),
                color: colors.token("indigo"),
              },
            ]}
            formatValue={(v) => `${v.toFixed(2)}/s`}
          />
        </ChartCard>
      </SectionGroup>
    </div>
  );
}
