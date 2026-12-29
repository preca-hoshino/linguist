import { useState } from "react";
import { Activity, Coins, Cpu, Database } from "lucide-react";
import { useTranslation } from "react-i18next";
import type { ModelType } from "@/features/catalog/types";
import { Tabs, TabsList, TabsTrigger } from "@/components/ui/tabs";
import {
  fetchTrafficMonitoring,
  formatCompactNumber,
  type MonitoringQueryParams,
} from "../../api";
import { useMonitoringColors } from "../../palette";
import type { TrafficMonitoringResponse } from "../../types";
import { useScopedMonitoringData } from "../../use-scoped-monitoring-data";
import { ChartCard } from "../chart-card";
import { ComboChart } from "../charts/combo-chart";
import { DonutChart } from "../charts/donut-chart";
import { LineAreaChart } from "../charts/line-area-chart";
import { StackedBarChart } from "../charts/stacked-bar-chart";
import { MonitoringEntityCell, MonitoringModelCell, useMonitoringDirectory } from "../entity-link";
import { ModelTypeFilterSelect } from "../model-type-filter-select";
import { SectionGroup } from "../section-group";
import { StatKpiCard } from "../stat-kpi-card";

interface UsageViewProps {
  data: TrafficMonitoringResponse | null;
  loading: boolean;
  queryParams: MonitoringQueryParams;
  autoRefresh: boolean;
  pollIntervalMs: number;
}

const SYNC_ID = "monitoring-usage";

export function UsageView({
  data,
  loading,
  queryParams,
  autoRefresh,
  pollIntervalMs,
}: UsageViewProps) {
  const { t } = useTranslation();
  const colors = useMonitoringColors();
  const dir = useMonitoringDirectory(data?.meta);
  const [heroMode, setHeroMode] = useState<"tpm" | "volume">("tpm");
  const [distMetric, setDistMetric] = useState<"totalTokens" | "requestCount">("totalTokens");
  const [inputModelType, setInputModelType] = useState<ModelType | "">("");
  const [distModelType, setDistModelType] = useState<ModelType | "">("");

  const inputScoped = useScopedMonitoringData({
    modelType: inputModelType,
    baseData: data,
    baseLoading: loading,
    queryParams,
    autoRefresh,
    pollIntervalMs,
    fetcher: fetchTrafficMonitoring,
  });
  const distScoped = useScopedMonitoringData({
    modelType: distModelType,
    baseData: data,
    baseLoading: loading,
    queryParams,
    autoRefresh,
    pollIntervalMs,
    fetcher: fetchTrafficMonitoring,
  });

  const buckets = data?.buckets ?? [];
  const inputBuckets = inputScoped.data?.buckets ?? [];
  const hasInputTraffic = inputBuckets.some((b) => b.totalRequests > 0);
  const distData = distScoped.data;
  const distLoading = distScoped.loading;
  const totals = data?.totals;
  const hasTraffic = buckets.some((b) => b.totalRequests > 0);
  const cacheHitRate = totals?.cacheHitRate ?? null;

  const tokenMixSlices = [
    {
      key: "input",
      label: t("monitoring.usage.series.input"),
      value: totals?.inputTokens ?? 0,
      color: colors.token("blue"),
    },
    {
      key: "output",
      label: t("monitoring.usage.series.output"),
      value: totals?.outputTokens ?? 0,
      color: colors.token("teal"),
    },
    {
      key: "cacheRead",
      label: t("monitoring.usage.series.cacheRead"),
      value: totals?.cacheReadTokens ?? 0,
      color: colors.token("emerald"),
    },
    {
      key: "cacheWrite",
      label: t("monitoring.usage.series.cacheWrite"),
      value: totals?.cacheCreationTokens ?? 0,
      color: colors.token("sky"),
    },
    {
      key: "reasoning",
      label: t("monitoring.usage.kpi.reasoning"),
      value: totals?.reasoningTokens ?? 0,
      color: colors.token("amber"),
    },
    {
      key: "extra",
      label: t("monitoring.usage.kpi.extra"),
      value: totals?.extraTokens ?? 0,
      color: colors.token("pink"),
    },
  ].filter((s) => s.value > 0);

  return (
    <div className="space-y-6">
      <div className="grid grid-cols-1 gap-4 sm:grid-cols-2 lg:grid-cols-4">
        <StatKpiCard
          loading={loading}
          title={t("monitoring.usage.kpi.totalRequests")}
          value={formatCompactNumber(totals?.totalRequests ?? 0)}
          exactValue={`${(totals?.totalRequests ?? 0).toLocaleString("en-US")} req`}
          subValue={t("monitoring.usage.kpi.avgRpm", {
            rpm: (totals?.avgRpm ?? 0).toFixed(2),
          })}
          helpText={t("monitoring.usage.kpi.totalRequestsHelp")}
          icon={<Activity className="size-4" />}
        />
        <StatKpiCard
          loading={loading}
          title={t("monitoring.usage.kpi.totalTokens")}
          value={formatCompactNumber(totals?.totalTokens ?? 0)}
          exactValue={`${(totals?.totalTokens ?? 0).toLocaleString("en-US")} tokens`}
          splitItems={[
            {
              label: t("monitoring.usage.kpi.input"),
              value: formatCompactNumber(totals?.inputTokens ?? 0),
            },
            {
              label: t("monitoring.usage.kpi.output"),
              value: formatCompactNumber(totals?.outputTokens ?? 0),
            },
          ]}
          helpText={t("monitoring.usage.kpi.totalTokensHelp")}
          icon={<Coins className="size-4" />}
        />
        <StatKpiCard
          loading={loading}
          title={t("monitoring.usage.kpi.cacheRead")}
          value={formatCompactNumber(totals?.cacheReadTokens ?? 0)}
          exactValue={`${(totals?.cacheReadTokens ?? 0).toLocaleString("en-US")} tokens`}
          splitItems={[
            {
              label: t("monitoring.usage.kpi.cacheWrite"),
              value: formatCompactNumber(totals?.cacheCreationTokens ?? 0),
            },
            {
              label: t("monitoring.usage.kpi.reasoning"),
              value: formatCompactNumber(totals?.reasoningTokens ?? 0),
            },
          ]}
          helpText={t("monitoring.usage.kpi.cacheReadHelp")}
          icon={<Database className="size-4" />}
        />
        <StatKpiCard
          loading={loading}
          title={t("monitoring.usage.kpi.cacheHitRate")}
          value={cacheHitRate === null ? "—" : cacheHitRate.toFixed(1)}
          unit={cacheHitRate === null ? undefined : "%"}
          progress={
            cacheHitRate === null
              ? undefined
              : {
                  value: cacheHitRate,
                  tone: "green",
                  leftLabel: `${t("monitoring.usage.kpi.extra")}: ${formatCompactNumber(totals?.extraTokens ?? 0)}`,
                  rightLabel: `${t("monitoring.usage.kpi.cacheReadShort")} ${formatCompactNumber(totals?.cacheReadTokens ?? 0)}`,
                }
          }
          splitItems={
            cacheHitRate === null
              ? [
                  { label: t("monitoring.usage.kpi.extra"), value: formatCompactNumber(totals?.extraTokens ?? 0) },
                  { label: t("monitoring.usage.kpi.cacheReadShort"), value: formatCompactNumber(totals?.cacheReadTokens ?? 0) },
                ]
              : undefined
          }
          helpText={t("monitoring.usage.kpi.cacheHitRateHelp")}
          icon={<Cpu className="size-4" />}
        />
      </div>

      <ChartCard
        fullWidth
        title={t("monitoring.usage.heroTitle")}
        helpText={t("monitoring.usage.heroHelp")}
        loading={loading}
        empty={!hasTraffic}
        controls={
          <Tabs
            value={heroMode}
            onValueChange={(v) => {
              setHeroMode(v as "tpm" | "volume");
            }}
          >
            <TabsList className="h-8">
              <TabsTrigger value="tpm" className="text-xs">
                {t("monitoring.usage.modeTpm")}
              </TabsTrigger>
              <TabsTrigger value="volume" className="text-xs">
                {t("monitoring.usage.modeVolume")}
              </TabsTrigger>
            </TabsList>
          </Tabs>
        }
      >
        <LineAreaChart
          height={250}
          syncId={SYNC_ID}
          data={buckets.map((b) => ({
            label: b.label,
            values: b.hasData === false
              ? { total: null, input: null, output: null }
              : heroMode === "tpm"
                ? { total: b.tpmTotal, input: b.tpmIn, output: b.tpmOut }
                : {
                    total: b.inputTokens + b.outputTokens,
                    input: b.inputTokens,
                    output: b.outputTokens,
                  },
          }))}
          series={[
            { key: "total", label: t("monitoring.usage.series.total"), color: colors.token("amber"), area: true },
            { key: "input", label: t("monitoring.usage.series.input"), color: colors.token("blue") },
            { key: "output", label: t("monitoring.usage.series.output"), color: colors.token("teal") },
          ]}
          formatValue={formatCompactNumber}
        />
      </ChartCard>

      <SectionGroup
        title={t("monitoring.usage.sections.trafficTitle")}
        subtitle={t("monitoring.usage.sections.trafficSub")}
        columns={3}
      >
        <ChartCard
          title={t("monitoring.usage.charts.requestsAndRpm")}
          helpText={t("monitoring.usage.charts.requestsAndRpmHelp")}
          loading={loading}
          empty={!hasTraffic}
        >
          <ComboChart
            syncId={SYNC_ID}
            data={buckets.map((b) => ({
              label: b.label,
              barValue: b.totalRequests,
              lineValue: b.hasData !== false ? b.rpm : null,
            }))}
            barLabel={t("monitoring.usage.series.requests")}
            lineLabel="RPM"
            barColor={colors.token("sky")}
            lineColor={colors.token("blue")}
            formatBar={formatCompactNumber}
            formatLine={(v) => `${v.toFixed(1)}/m`}
          />
        </ChartCard>

        <ChartCard
          title={t("monitoring.usage.charts.tierRpm")}
          helpText={t("monitoring.usage.charts.tierRpmHelp")}
          loading={loading}
          empty={!hasTraffic}
        >
          <StackedBarChart
            syncId={SYNC_ID}
            data={buckets.map((b) => ({
              label: b.label,
              values: { r0: b.rpm032k, r1: b.rpm32k128k, r2: b.rpm128kPlus },
            }))}
            series={[
              { key: "r0", label: "0–32K", color: colors.token("blue") },
              { key: "r1", label: "32K–128K", color: colors.token("teal") },
              { key: "r2", label: "128K+", color: colors.token("amber") },
            ]}
            formatValue={(v) => `${v.toFixed(1)}/m`}
          />
        </ChartCard>

        <ChartCard
          title={t("monitoring.usage.charts.tierTpm")}
          helpText={t("monitoring.usage.charts.tierTpmHelp")}
          loading={loading}
          empty={!hasTraffic}
        >
          <StackedBarChart
            syncId={SYNC_ID}
            data={buckets.map((b) => ({
              label: b.label,
              values: { t0: b.tpm032k, t1: b.tpm32k128k, t2: b.tpm128kPlus },
            }))}
            series={[
              { key: "t0", label: "0–32K", color: colors.token("blue") },
              { key: "t1", label: "32K–128K", color: colors.token("teal") },
              { key: "t2", label: "128K+", color: colors.token("amber") },
            ]}
            formatValue={formatCompactNumber}
          />
        </ChartCard>
      </SectionGroup>

      <SectionGroup
        title={t("monitoring.usage.sections.payloadTitle")}
        subtitle={t("monitoring.usage.sections.payloadSub")}
        columns={2}
      >
        <ChartCard
          title={t("monitoring.usage.charts.perReqInput")}
          helpText={t("monitoring.usage.charts.perReqInputHelp")}
          loading={inputScoped.loading}
          empty={!hasInputTraffic}
          controls={
            <ModelTypeFilterSelect value={inputModelType} onChange={setInputModelType} />
          }
        >
          <LineAreaChart
            syncId={SYNC_ID}
            data={inputBuckets.map((b) => ({
              label: b.label,
              values: b.hasData !== false
                ? {
                    p99: b.p99InputTokens,
                    p90: b.p90InputTokens,
                    p50: b.p50InputTokens,
                    avg: b.avgInputTokens,
                  }
                : { p99: null, p90: null, p50: null, avg: null },
            }))}
            series={[
              { key: "p99", label: "P99", color: colors.token("rose"), dashed: true },
              { key: "p90", label: "P90", color: colors.token("sky"), dashed: true },
              { key: "p50", label: "P50", color: colors.token("teal") },
              { key: "avg", label: t("monitoring.avg"), color: colors.token("blue"), area: true },
            ]}
            formatValue={formatCompactNumber}
          />
        </ChartCard>

        <ChartCard
          title={t("monitoring.usage.charts.perReqOutput")}
          helpText={t("monitoring.usage.charts.perReqOutputHelp")}
          loading={loading}
          empty={!hasTraffic}
        >
          <LineAreaChart
            syncId={SYNC_ID}
            data={buckets.map((b) => ({
              label: b.label,
              values: b.hasData !== false
                ? {
                    p99: b.p99OutputTokens,
                    p90: b.p90OutputTokens,
                    p50: b.p50OutputTokens,
                    avg: b.avgOutputTokens,
                  }
                : { p99: null, p90: null, p50: null, avg: null },
            }))}
            series={[
              { key: "p99", label: "P99", color: colors.token("amber"), dashed: true },
              { key: "p90", label: "P90", color: colors.token("indigo"), dashed: true },
              { key: "p50", label: "P50", color: colors.token("emerald") },
              { key: "avg", label: t("monitoring.avg"), color: colors.token("teal"), area: true },
            ]}
            formatValue={formatCompactNumber}
          />
        </ChartCard>

        <ChartCard
          title={t("monitoring.usage.charts.reasoningExtra")}
          helpText={t("monitoring.usage.charts.reasoningExtraHelp")}
          loading={loading}
          empty={!hasTraffic}
        >
          <StackedBarChart
            syncId={SYNC_ID}
            data={buckets.map((b) => ({
              label: b.label,
              values: { reasoning: b.reasoningTokens, extra: b.extraTokensTotal },
            }))}
            series={[
              { key: "reasoning", label: t("monitoring.usage.kpi.reasoning"), color: colors.token("amber") },
              { key: "extra", label: t("monitoring.usage.kpi.extra"), color: colors.token("pink") },
            ]}
            formatValue={formatCompactNumber}
          />
        </ChartCard>

        <ChartCard
          title={t("monitoring.usage.charts.tokenMix")}
          helpText={t("monitoring.usage.charts.tokenMixHelp")}
          loading={loading}
          empty={tokenMixSlices.length === 0}
        >
          <DonutChart
            slices={tokenMixSlices}
            centerLabel={t("monitoring.usage.charts.tokenMixCenter")}
            formatValue={formatCompactNumber}
          />
        </ChartCard>
      </SectionGroup>

      <SectionGroup
        title={t("monitoring.usage.sections.cacheTitle")}
        subtitle={t("monitoring.usage.sections.cacheSub")}
        columns={2}
      >
        <ChartCard
          title={t("monitoring.usage.charts.cacheReadWrite")}
          helpText={t("monitoring.usage.charts.cacheReadWriteHelp")}
          loading={loading}
          empty={!hasTraffic}
        >
          <StackedBarChart
            syncId={SYNC_ID}
            data={buckets.map((b) => ({
              label: b.label,
              values: { read: b.cacheReadTokens, write: b.cacheCreationTokens },
            }))}
            series={[
              { key: "read", label: t("monitoring.usage.series.cacheRead"), color: colors.token("emerald") },
              { key: "write", label: t("monitoring.usage.series.cacheWrite"), color: colors.token("sky") },
            ]}
            formatValue={formatCompactNumber}
          />
        </ChartCard>

        <ChartCard
          title={t("monitoring.usage.charts.cacheHitRate")}
          helpText={t("monitoring.usage.charts.cacheHitRateHelp")}
          loading={loading}
          empty={!hasTraffic}
        >
          <LineAreaChart
            syncId={SYNC_ID}
            yDomain={[0, 100]}
            data={buckets.map((b) => ({
              label: b.label,
              values: { hitRate: b.cacheHitRate },
            }))}
            series={[{ key: "hitRate", label: t("monitoring.usage.kpi.cacheHitRate"), color: colors.token("emerald"), area: true }]}
            formatValue={(v) => `${v.toFixed(1)}%`}
          />
        </ChartCard>
      </SectionGroup>

      <SectionGroup
        title={t("monitoring.usage.sections.distTitle")}
        subtitle={t("monitoring.usage.sections.distSub")}
        columns={2}
        controls={
          <div className="flex flex-wrap items-center gap-1.5">
            <ModelTypeFilterSelect value={distModelType} onChange={setDistModelType} />
            <Tabs
              value={distMetric}
              onValueChange={(v) => {
                setDistMetric(v as "totalTokens" | "requestCount");
              }}
            >
              <TabsList className="h-8">
                <TabsTrigger value="totalTokens" className="text-xs">
                  {t("monitoring.usage.byTokens")}
                </TabsTrigger>
                <TabsTrigger value="requestCount" className="text-xs">
                  {t("monitoring.usage.byRequests")}
                </TabsTrigger>
              </TabsList>
            </Tabs>
          </div>
        }
      >
        <ChartCard
          title={t("monitoring.usage.charts.byProvider")}
          loading={distLoading}
          empty={(distData?.distributionByProvider.length ?? 0) === 0}
        >
          <DonutChart
            slices={(distData?.distributionByProvider ?? []).map((s) => {
              const entity = s.id === "__other__" ? undefined : dir.resolveProvider(s.id, s.name);
              return {
                key: s.id,
                label: entity?.name ?? s.name,
                subLabel: entity?.slug || undefined,
                icon: entity?.icon,
                leading: entity ? <MonitoringEntityCell entity={entity} /> : undefined,
                value: s[distMetric],
                color: colors.entity(s.id),
              };
            })}
            centerLabel={
              distMetric === "totalTokens"
                ? t("monitoring.usage.centerTokens")
                : t("monitoring.usage.centerRequests")
            }
            formatValue={formatCompactNumber}
          />
        </ChartCard>

        <ChartCard
          title={t("monitoring.usage.charts.byModel")}
          loading={distLoading}
          empty={(distData?.distributionByModel.length ?? 0) === 0}
        >
          <DonutChart
            slices={(distData?.distributionByModel ?? []).map((s) => {
              const entity = s.id === "__other__" ? undefined : dir.resolveModel(s.id, s.name);
              return {
                key: s.id,
                label: entity?.name ?? s.name,
                subLabel: entity?.slug || undefined,
                icon: entity?.icon,
                parentIcon: entity?.parentIcon,
                leading: entity ? <MonitoringModelCell entity={entity} /> : undefined,
                value: s[distMetric],
                color: colors.entity(s.id),
              };
            })}
            centerLabel={
              distMetric === "totalTokens"
                ? t("monitoring.usage.centerTokens")
                : t("monitoring.usage.centerRequests")
            }
            formatValue={formatCompactNumber}
          />
        </ChartCard>

        <ChartCard
          title={t("monitoring.usage.charts.byProject")}
          loading={distLoading}
          empty={(distData?.distributionByProject.length ?? 0) === 0}
        >
          <DonutChart
            slices={(distData?.distributionByProject ?? []).map((s) => {
              const entity = s.id === "__other__" ? undefined : dir.resolveProject(s.id, s.name);
              return {
                key: s.id,
                label: entity?.name ?? s.name,
                subLabel: entity?.slug || undefined,
                icon: entity?.icon,
                leading: entity ? <MonitoringEntityCell entity={entity} /> : undefined,
                value: s[distMetric],
                color: colors.entity(s.id),
              };
            })}
            centerLabel={
              distMetric === "totalTokens"
                ? t("monitoring.usage.centerTokens")
                : t("monitoring.usage.centerRequests")
            }
            formatValue={formatCompactNumber}
          />
        </ChartCard>

        <ChartCard
          title={t("monitoring.usage.charts.byCallModel")}
          loading={distLoading}
          empty={(distData?.distributionByCallModel.length ?? 0) === 0}
        >
          <DonutChart
            slices={(distData?.distributionByCallModel ?? []).map((s) => {
              const entity = s.id === "__other__" ? undefined : dir.resolveCallModel(s.id, s.name);
              return {
                key: s.id,
                label: entity?.name ?? s.name,
                subLabel: entity?.slug || undefined,
                icon: entity?.icon,
                parentIcon: entity?.parentIcon,
                leading: entity ? <MonitoringModelCell entity={entity} /> : undefined,
                value: s[distMetric],
                color: colors.entity(s.id),
              };
            })}
            centerLabel={
              distMetric === "totalTokens"
                ? t("monitoring.usage.centerTokens")
                : t("monitoring.usage.centerRequests")
            }
            formatValue={formatCompactNumber}
          />
        </ChartCard>
      </SectionGroup>
    </div>
  );
}
