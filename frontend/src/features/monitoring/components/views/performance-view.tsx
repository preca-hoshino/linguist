import { useState } from "react";
import { Clock, Gauge, Timer, Zap } from "lucide-react";
import { useTranslation } from "react-i18next";
import type { ModelType } from "@/features/catalog/types";
import { Tabs, TabsList, TabsTrigger } from "@/components/ui/tabs";
import {
  fetchPerformanceMonitoring,
  formatCompactNumber,
  formatMs,
  type MonitoringQueryParams,
} from "../../api";
import { useMonitoringColors } from "../../palette";
import type { PerformanceMonitoringResponse } from "../../types";
import { useScopedMonitoringData } from "../../use-scoped-monitoring-data";
import { ChartCard } from "../chart-card";
import { HorizontalBarChart } from "../charts/horizontal-bar-chart";
import { LineAreaChart } from "../charts/line-area-chart";
import { ScatterChart } from "../charts/scatter-chart";
import { StackedBarChart } from "../charts/stacked-bar-chart";
import { MonitoringEntityCell, useMonitoringDirectory } from "../entity-link";
import { ModelTypeFilterSelect } from "../model-type-filter-select";
import { SectionGroup } from "../section-group";
import { StatKpiCard } from "../stat-kpi-card";

interface PerformanceViewProps {
  data: PerformanceMonitoringResponse | null;
  loading: boolean;
  queryParams: MonitoringQueryParams;
  autoRefresh: boolean;
  pollIntervalMs: number;
}

const SYNC_ID = "monitoring-performance";

export function PerformanceView({
  data,
  loading,
  queryParams,
  autoRefresh,
  pollIntervalMs,
}: PerformanceViewProps) {
  const { t } = useTranslation();
  const colors = useMonitoringColors();
  const dir = useMonitoringDirectory(data?.meta);
  const [heroScope, setHeroScope] = useState<"all" | "pre_first" | "gateway">("all");
  const [heroModelType, setHeroModelType] = useState<ModelType | "">("");
  const [durationModelType, setDurationModelType] = useState<ModelType | "">("");

  const heroScoped = useScopedMonitoringData({
    modelType: heroModelType,
    baseData: data,
    baseLoading: loading,
    queryParams,
    autoRefresh,
    pollIntervalMs,
    fetcher: fetchPerformanceMonitoring,
  });
  const durationScoped = useScopedMonitoringData({
    modelType: durationModelType,
    baseData: data,
    baseLoading: loading,
    queryParams,
    autoRefresh,
    pollIntervalMs,
    fetcher: fetchPerformanceMonitoring,
  });

  const buckets = data?.buckets ?? [];
  const heroBuckets = heroScoped.data?.buckets ?? [];
  const durationBuckets = durationScoped.data?.buckets ?? [];
  const summary = data?.summary;
  const quadrant = data?.modelQuadrant ?? [];
  const histogram = data?.ttftHistogram ?? [];
  const providerBench = data?.providerBenchmarks ?? [];
  const isPositive = (value: number | null | undefined) => value != null && value > 0;
  const hasPerf = buckets.some(
    (b) => isPositive(b.ttftP50) || isPositive(b.decodeTpsAvg) || isPositive(b.durationP50),
  );
  const hasHeroPerf = heroBuckets.some(
    (b) =>
      isPositive(b.ttftP50) ||
      isPositive(b.decodeTpsAvg) ||
      isPositive(b.durationP50) ||
      isPositive(b.avgUpstreamHeaderMs),
  );
  const hasDurationPerf = durationBuckets.some(
    (b) => isPositive(b.durationP50) || isPositive(b.avgTotalDurationMs),
  );

  return (
    <div className="space-y-6">
      <div className="grid grid-cols-1 gap-4 sm:grid-cols-2 lg:grid-cols-4">
        <StatKpiCard
          loading={loading}
          title={t("monitoring.performance.kpi.ttft")}
          value={formatMs(summary?.ttftP50 ?? 0)}
          splitItems={[
            { label: "P90", value: formatMs(summary?.ttftP90 ?? 0) },
            { label: t("monitoring.performance.kpi.gateway"), value: formatMs(summary?.avgGatewayOverheadMs ?? 0) },
          ]}
          helpText={t("monitoring.performance.kpi.ttftHelp")}
          icon={<Zap className="size-4" />}
        />
        <StatKpiCard
          loading={loading}
          title={t("monitoring.performance.kpi.tpot")}
          value={formatMs(summary?.tpotP50 ?? 0)}
          subValue={t("monitoring.performance.kpi.tpotSub")}
          helpText={t("monitoring.performance.kpi.tpotHelp")}
          icon={<Timer className="size-4" />}
        />
        <StatKpiCard
          loading={loading}
          title={t("monitoring.performance.kpi.decodeTps")}
          value={(summary?.decodeTpsAvg ?? 0).toFixed(1)}
          unit="t/s"
          subValue={`P50 ${(summary?.decodeTpsP50 ?? 0).toFixed(1)} t/s`}
          helpText={t("monitoring.performance.kpi.decodeTpsHelp")}
          icon={<Gauge className="size-4" />}
        />
        <StatKpiCard
          loading={loading}
          title={t("monitoring.performance.kpi.duration")}
          value={formatMs(summary?.durationP50 ?? 0)}
          subValue={`P90 ${formatMs(summary?.durationP90 ?? 0)}`}
          helpText={t("monitoring.performance.kpi.durationHelp")}
          icon={<Clock className="size-4" />}
        />
      </div>

      <ChartCard
        fullWidth
        title={t("monitoring.performance.heroTitle")}
        helpText={t("monitoring.performance.heroHelp")}
        loading={heroScoped.loading}
        empty={!hasHeroPerf}
        controls={
          <div className="flex flex-wrap items-center gap-1.5">
            <ModelTypeFilterSelect value={heroModelType} onChange={setHeroModelType} />
            <Tabs
              value={heroScope}
              onValueChange={(v) => {
                setHeroScope(v as "all" | "pre_first" | "gateway");
              }}
            >
              <TabsList className="h-8">
                <TabsTrigger value="all" className="text-xs">
                  {t("monitoring.performance.scopeAll")}
                </TabsTrigger>
                <TabsTrigger value="pre_first" className="text-xs">
                  {t("monitoring.performance.scopePreFirst")}
                </TabsTrigger>
                <TabsTrigger value="gateway" className="text-xs">
                  {t("monitoring.performance.scopeGateway")}
                </TabsTrigger>
              </TabsList>
            </Tabs>
          </div>
        }
      >
        <StackedBarChart
          height={250}
          syncId={SYNC_ID}
          data={heroBuckets.map((b) => {
            const ttft = b.avgTtftMs ?? 0;
            const upstreamHeader = b.avgUpstreamHeaderMs ?? 0;
            const ttftWait = Math.max(0, ttft - upstreamHeader);
            const values: Record<string, number> =
              heroScope === "gateway"
                ? { routing: b.avgRoutingMs ?? 0, prep: b.avgAttemptPrepMs ?? 0 }
                : heroScope === "pre_first"
                  ? {
                      gateway: b.avgGatewayOverheadMs ?? 0,
                      header: upstreamHeader,
                      wait: ttftWait,
                    }
                  : {
                      gateway: b.avgGatewayOverheadMs ?? 0,
                      header: upstreamHeader,
                      wait: ttftWait,
                      gen: b.avgGenerationMs ?? 0,
                    };
            return { label: b.label, values };
          })}
          series={
            heroScope === "gateway"
              ? [
                  { key: "routing", label: t("monitoring.performance.series.routing"), color: colors.token("indigo") },
                  { key: "prep", label: t("monitoring.performance.series.prep"), color: colors.token("sky") },
                ]
              : heroScope === "pre_first"
                ? [
                    { key: "gateway", label: t("monitoring.performance.series.gateway"), color: colors.token("indigo") },
                    { key: "header", label: t("monitoring.performance.series.header"), color: colors.token("teal") },
                    { key: "wait", label: t("monitoring.performance.series.wait"), color: colors.token("amber") },
                  ]
                : [
                    { key: "gateway", label: t("monitoring.performance.series.gateway"), color: colors.token("indigo") },
                    { key: "header", label: t("monitoring.performance.series.header"), color: colors.token("teal") },
                    { key: "wait", label: t("monitoring.performance.series.wait"), color: colors.token("amber") },
                    { key: "gen", label: t("monitoring.performance.series.generation"), color: colors.token("blue") },
                  ]
          }
          formatValue={formatMs}
        />
      </ChartCard>

      <SectionGroup
        title={t("monitoring.performance.sections.latencyTitle")}
        subtitle={t("monitoring.performance.sections.latencySub")}
        columns={3}
      >
        <ChartCard
          title={t("monitoring.performance.charts.duration")}
          helpText={t("monitoring.performance.charts.durationHelp")}
          loading={durationScoped.loading}
          empty={!hasDurationPerf}
          controls={
            <ModelTypeFilterSelect value={durationModelType} onChange={setDurationModelType} />
          }
        >
          <LineAreaChart
            syncId={SYNC_ID}
            data={durationBuckets.map((b) => ({
              label: b.label,
              values: {
                p99: b.durationP99,
                p90: b.durationP90,
                p50: b.durationP50,
                avg: b.avgTotalDurationMs,
              },
            }))}
            series={[
              { key: "p99", label: "P99", color: colors.token("indigo") },
              { key: "p90", label: "P90", color: colors.token("sky") },
              { key: "p50", label: "P50", color: colors.token("amber") },
              { key: "avg", label: "AVG", color: colors.token("emerald") },
            ]}
            formatValue={formatMs}
          />
        </ChartCard>

        <ChartCard
          title={t("monitoring.performance.charts.ttft")}
          helpText={t("monitoring.performance.charts.ttftHelp")}
          loading={loading}
          empty={!hasPerf}
        >
          <LineAreaChart
            syncId={SYNC_ID}
            data={buckets.map((b) => ({
              label: b.label,
              values: {
                p99: b.ttftP99,
                p90: b.ttftP90,
                p50: b.ttftP50,
                avg: b.avgTtftMs,
              },
            }))}
            series={[
              { key: "p99", label: "P99", color: colors.token("indigo") },
              { key: "p90", label: "P90", color: colors.token("sky") },
              { key: "p50", label: "P50", color: colors.token("amber") },
              { key: "avg", label: "AVG", color: colors.token("emerald") },
            ]}
            formatValue={formatMs}
          />
        </ChartCard>

        <ChartCard
          title={t("monitoring.performance.charts.tpot")}
          helpText={t("monitoring.performance.charts.tpotHelp")}
          loading={loading}
          empty={!hasPerf}
        >
          <LineAreaChart
            syncId={SYNC_ID}
            data={buckets.map((b) => ({
              label: b.label,
              values: { p99: b.tpotP99, p90: b.tpotP90, p50: b.tpotP50, avg: b.tpotAvg },
            }))}
            series={[
              { key: "p99", label: "P99", color: colors.token("indigo") },
              { key: "p90", label: "P90", color: colors.token("sky") },
              { key: "p50", label: "P50", color: colors.token("amber") },
              { key: "avg", label: "AVG", color: colors.token("emerald") },
            ]}
            formatValue={formatMs}
          />
        </ChartCard>
      </SectionGroup>

      <SectionGroup
        title={t("monitoring.performance.sections.throughputTitle")}
        subtitle={t("monitoring.performance.sections.throughputSub")}
        columns={2}
      >
        <ChartCard
          title={t("monitoring.performance.charts.decodeTps")}
          helpText={t("monitoring.performance.charts.decodeTpsHelp")}
          loading={loading}
          empty={!hasPerf}
        >
          <LineAreaChart
            syncId={SYNC_ID}
            data={buckets.map((b) => ({
              label: b.label,
              values: {
                p99: b.decodeTpsP99,
                p90: b.decodeTpsP90,
                p50: b.decodeTpsP50,
                avg: b.decodeTpsAvg,
              },
            }))}
            series={[
              { key: "p99", label: "P99", color: colors.token("rose"), dashed: true },
              { key: "p90", label: "P90", color: colors.token("indigo") },
              { key: "p50", label: "P50", color: colors.token("teal") },
              { key: "avg", label: "AVG", color: colors.token("blue"), area: true },
            ]}
            formatValue={(v) => `${v.toFixed(1)} t/s`}
          />
        </ChartCard>

        <ChartCard
          title={t("monitoring.performance.charts.e2eTps")}
          helpText={t("monitoring.performance.charts.e2eTpsHelp")}
          loading={loading}
          empty={!hasPerf}
        >
          <LineAreaChart
            syncId={SYNC_ID}
            data={buckets.map((b) => ({
              label: b.label,
              values: {
                p99: b.e2eTpsP99,
                p90: b.e2eTpsP90,
                p50: b.e2eTpsP50,
                avg: b.avgE2eTps,
              },
            }))}
            series={[
              { key: "p99", label: "P99", color: colors.token("rose"), dashed: true },
              { key: "p90", label: "P90", color: colors.token("indigo") },
              { key: "p50", label: "P50", color: colors.token("teal") },
              { key: "avg", label: "AVG", color: colors.token("amber"), area: true },
            ]}
            formatValue={(v) => `${v.toFixed(1)} t/s`}
          />
        </ChartCard>

        <ChartCard
          title={t("monitoring.performance.charts.ttftHist")}
          helpText={t("monitoring.performance.charts.ttftHistHelp")}
          loading={loading}
          empty={histogram.every((h) => h.count === 0)}
        >
          <StackedBarChart
            showLegend={false}
            data={histogram.map((h) => ({
              label: h.name,
              values: { count: h.count },
            }))}
            series={[
              {
                key: "count",
                label: t("monitoring.performance.series.requests"),
                color: colors.token("blue"),
              },
            ]}
            formatValue={formatCompactNumber}
          />
        </ChartCard>

        <ChartCard
          title={t("monitoring.performance.charts.streamCompare")}
          helpText={t("monitoring.performance.charts.streamCompareHelp")}
          loading={loading}
          empty={(data?.streamComparison ?? []).length === 0}
        >
          <HorizontalBarChart
            showShare
            items={(data?.streamComparison ?? []).map((item) => {
              const isStream = item.mode === "stream";
              return {
                key: item.mode,
                label: isStream
                  ? t("monitoring.routing.streamSse")
                  : t("monitoring.routing.nonStreamJson"),
                value: item.requestCount,
                subLabel: `TTFT ${formatMs(item.avgTtftMs)} · E2E ${formatMs(item.avgTotalDurationMs)} · ${item.avgDecodeTps.toFixed(1)} t/s`,
                color: isStream ? colors.token("blue") : colors.token("teal"),
              };
            })}
            formatValue={formatCompactNumber}
          />
        </ChartCard>
      </SectionGroup>

      <SectionGroup
        title={t("monitoring.performance.sections.benchmarkTitle")}
        subtitle={t("monitoring.performance.sections.benchmarkSub")}
        columns={2}
      >
        <ChartCard
          title={t("monitoring.performance.charts.quadrant")}
          helpText={t("monitoring.performance.charts.quadrantHelp")}
          loading={loading}
          empty={quadrant.length === 0}
        >
          <ScatterChart
            points={quadrant.map((q) => {
              const entity = dir.resolveModel(q.modelId, q.modelName, q.providerId);
              return {
                key: `${q.providerId}/${q.modelId}`,
                label: entity.name,
                subLabel: q.providerName,
                icon: entity.icon,
                x: q.avgTtftMs,
                y: q.avgDecodeTps,
                size: q.requestCount,
                color: colors.entity(`${q.providerId}/${q.modelId}`),
              };
            })}
            xLabel={t("monitoring.performance.charts.xTtft")}
            yLabel={t("monitoring.performance.charts.yDecodeTps")}
          />
        </ChartCard>

        <ChartCard
          title={t("monitoring.performance.charts.providerBench")}
          helpText={t("monitoring.performance.charts.providerBenchHelp")}
          loading={loading}
          empty={providerBench.length === 0}
        >
          <HorizontalBarChart
            showRank
            items={providerBench.map((p) => {
              const entity = dir.resolveProvider(p.providerId, p.providerName);
              return {
                key: p.providerId,
                label: entity.name,
                leading: <MonitoringEntityCell entity={entity} />,
                value: p.avgDecodeTps,
                subLabel: `TTFT ${formatMs(p.avgTtftMs)} · TPOT ${formatMs(p.avgTpotMs)}`,
                color: colors.entity(p.providerId),
              };
            })}
            formatValue={(v) => `${v.toFixed(1)} t/s`}
          />
        </ChartCard>
      </SectionGroup>

      <SectionGroup
        title={t("monitoring.performance.sections.gatewayTitle")}
        subtitle={t("monitoring.performance.sections.gatewaySub")}
        columns={3}
      >
        <ChartCard
          title={t("monitoring.performance.charts.gatewayOverhead")}
          helpText={t("monitoring.performance.charts.gatewayOverheadHelp")}
          loading={loading}
          empty={!hasPerf}
        >
          <LineAreaChart
            syncId={SYNC_ID}
            data={buckets.map((b) => ({
              label: b.label,
              values: {
                p99: b.p99GatewayOverheadMs,
                p90: b.p90GatewayOverheadMs,
                p50: b.p50GatewayOverheadMs,
                avg: b.avgGatewayOverheadMs,
              },
            }))}
            series={[
              { key: "p99", label: "P99", color: colors.token("rose"), dashed: true },
              { key: "p90", label: "P90", color: colors.token("blue") },
              { key: "p50", label: "P50", color: colors.token("teal") },
              { key: "avg", label: "AVG", color: colors.token("indigo"), area: true },
            ]}
            formatValue={formatMs}
          />
        </ChartCard>

        <ChartCard
          title={t("monitoring.performance.charts.scriptStages")}
          helpText={t("monitoring.performance.charts.scriptStagesHelp")}
          loading={loading}
          empty={!hasPerf}
        >
          <LineAreaChart
            syncId={SYNC_ID}
            data={buckets.map((b) => ({
              label: b.label,
              values: { routing: b.avgRoutingMs, prep: b.avgAttemptPrepMs },
            }))}
            series={[
              { key: "routing", label: t("monitoring.performance.series.routing"), color: colors.token("indigo"), area: true },
              { key: "prep", label: t("monitoring.performance.series.prep"), color: colors.token("sky") },
            ]}
            formatValue={formatMs}
            showTotalInTooltip
          />
        </ChartCard>

        <ChartCard
          title={t("monitoring.performance.charts.upstreamHeader")}
          helpText={t("monitoring.performance.charts.upstreamHeaderHelp")}
          loading={loading}
          empty={!hasPerf}
        >
          <LineAreaChart
            syncId={SYNC_ID}
            data={buckets.map((b) => ({
              label: b.label,
              values: { header: b.avgUpstreamHeaderMs },
            }))}
            series={[{ key: "header", label: "Header TTFB", color: colors.token("teal"), area: true }]}
            formatValue={formatMs}
          />
        </ChartCard>
      </SectionGroup>
    </div>
  );
}
