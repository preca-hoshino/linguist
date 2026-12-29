import { ArrowRight, GitBranch, Radio, RefreshCw, ShieldCheck } from "lucide-react";
import { useTranslation } from "react-i18next";
import { formatCompactNumber } from "../../api";
import { useMonitoringColors } from "../../palette";
import type { RoutingMonitoringResponse } from "../../types";
import { ChartCard } from "../chart-card";
import { DonutChart } from "../charts/donut-chart";
import { HorizontalBarChart } from "../charts/horizontal-bar-chart";
import { StackedBarChart } from "../charts/stacked-bar-chart";
import { MonitoringEntityCell, MonitoringModelCell, useMonitoringDirectory } from "../entity-link";
import { SectionGroup } from "../section-group";
import { StatKpiCard } from "../stat-kpi-card";

interface RoutingViewProps {
  data: RoutingMonitoringResponse | null;
  loading: boolean;
}

const SYNC_ID = "monitoring-routing";

export function RoutingView({ data, loading }: RoutingViewProps) {
  const { t } = useTranslation();
  const colors = useMonitoringColors();
  const dir = useMonitoringDirectory(data?.meta);

  const buckets = data?.buckets ?? [];
  const summary = data?.summary;
  const ruleKeys = data?.ruleSeriesKeys ?? [];
  const ruleStats = data?.ruleStats ?? [];
  const providerStats = data?.providerStats ?? [];
  const finishReasons = data?.finishReasons ?? [];
  const streamSplit = data?.streamSplit ?? { streamCount: 0, nonStreamCount: 0 };
  const attemptDist = data?.attemptDistribution ?? [];
  const mappings = data?.callModelMappings ?? [];
  const tokenSources = data?.tokenSources ?? [];
  const hasRouting = buckets.some(
    (b) => b.status2xx + b.status4xx + b.status5xx + b.statusOther > 0,
  );

  const firstTryRate = summary?.firstTrySuccessRate ?? 0;
  const streamRate = summary?.streamRate ?? 0;

  return (
    <div className="space-y-6">
      <div className="grid grid-cols-1 gap-4 sm:grid-cols-2 lg:grid-cols-4">
        <StatKpiCard
          loading={loading}
          title={t("monitoring.routing.kpi.activeRules")}
          value={String(summary?.activeRules ?? 0)}
          subValue={t("monitoring.routing.kpi.activeRulesSub")}
          helpText={t("monitoring.routing.kpi.activeRulesHelp")}
          icon={<GitBranch className="size-4" />}
        />
        <StatKpiCard
          loading={loading}
          title={t("monitoring.routing.kpi.firstTryRate")}
          value={firstTryRate.toFixed(2)}
          unit="%"
          progress={{
            value: firstTryRate,
            tone: firstTryRate >= 98 ? "green" : firstTryRate >= 90 ? "amber" : "red",
            leftLabel: t("monitoring.routing.kpi.firstTryLeft"),
          }}
          helpText={t("monitoring.routing.kpi.firstTryHelp")}
          icon={<ShieldCheck className="size-4" />}
        />
        <StatKpiCard
          loading={loading}
          title={t("monitoring.routing.kpi.fallbackSuccess")}
          value={formatCompactNumber(summary?.retrySuccessCount ?? 0)}
          exactValue={`${(summary?.retrySuccessCount ?? 0).toLocaleString("en-US")} req`}
          subValue={t("monitoring.routing.kpi.recoveryRate", {
            rate: (summary?.retryRecoveryRate ?? 0).toFixed(1),
          })}
          helpText={t("monitoring.routing.kpi.fallbackHelp")}
          tone={(summary?.retrySuccessCount ?? 0) > 0 ? "amber" : "default"}
          icon={<RefreshCw className="size-4" />}
        />
        <StatKpiCard
          loading={loading}
          title={t("monitoring.routing.kpi.streamRate")}
          value={streamRate.toFixed(1)}
          unit="%"
          progress={{
            value: streamRate,
            tone: "blue",
            leftLabel: `${t("monitoring.routing.streamShort")} ${formatCompactNumber(streamSplit.streamCount)}`,
            rightLabel: `${t("monitoring.routing.nonStreamShort")} ${formatCompactNumber(streamSplit.nonStreamCount)}`,
          }}
          helpText={t("monitoring.routing.kpi.streamHelp")}
          icon={<Radio className="size-4" />}
        />
      </div>

      <ChartCard
        fullWidth
        title={t("monitoring.routing.charts.ruleTrend")}
        helpText={t("monitoring.routing.charts.ruleTrendHelp")}
        loading={loading}
        empty={!hasRouting || ruleKeys.length === 0}
      >
        <StackedBarChart
          height={250}
          syncId={SYNC_ID}
          data={buckets.map((b) => ({ label: b.label, values: b.ruleCounts }))}
          series={ruleKeys.map((k) => ({
            key: k,
            label: k,
            color: colors.entity(k),
          }))}
          formatValue={formatCompactNumber}
        />
      </ChartCard>

      <SectionGroup
        title={t("monitoring.routing.sections.outcomesTitle")}
        subtitle={t("monitoring.routing.sections.outcomesSub")}
        columns={2}
      >
        <ChartCard
          title={t("monitoring.routing.charts.attemptOutcomeTrend")}
          helpText={t("monitoring.routing.charts.attemptOutcomeTrendHelp")}
          loading={loading}
          empty={!hasRouting}
        >
          <StackedBarChart
            syncId={SYNC_ID}
            data={buckets.map((b) => ({
              label: b.label,
              values: {
                firstTry: b.firstTrySuccess,
                retryOk: b.retrySuccess,
                failed: b.finalError,
              },
            }))}
            series={[
              { key: "firstTry", label: t("monitoring.routing.series.firstTry"), color: colors.token("emerald") },
              { key: "retryOk", label: t("monitoring.routing.series.retryOk"), color: colors.token("amber") },
              { key: "failed", label: t("monitoring.routing.series.finalFail"), color: colors.token("rose") },
            ]}
            formatValue={formatCompactNumber}
          />
        </ChartCard>

        <ChartCard
          title={t("monitoring.routing.charts.statusCodeTrend")}
          helpText={t("monitoring.routing.charts.statusCodeTrendHelp")}
          loading={loading}
          empty={!hasRouting}
        >
          <StackedBarChart
            syncId={SYNC_ID}
            data={buckets.map((b) => ({
              label: b.label,
              values: {
                s2xx: b.status2xx,
                s4xx: b.status4xx,
                s5xx: b.status5xx,
                other: b.statusOther,
              },
            }))}
            series={[
              { key: "s2xx", label: "2xx", color: colors.token("emerald") },
              { key: "s4xx", label: "4xx", color: colors.token("amber") },
              { key: "s5xx", label: "5xx", color: colors.token("rose") },
              { key: "other", label: t("monitoring.routing.series.other"), color: colors.token("neutral") },
            ]}
            formatValue={formatCompactNumber}
          />
        </ChartCard>
      </SectionGroup>

      <SectionGroup
        title={t("monitoring.routing.sections.ranksTitle")}
        subtitle={t("monitoring.routing.sections.ranksSub")}
        columns={2}
      >
        <ChartCard
          title={t("monitoring.routing.charts.ruleHits")}
          helpText={t("monitoring.routing.charts.ruleHitsHelp")}
          loading={loading}
          empty={ruleStats.length === 0}
        >
          <HorizontalBarChart
            showRank
            showShare
            items={ruleStats.slice(0, 8).map((r) => {
              const entity = dir.resolveRoute(r.ruleId || "(default)");
              return {
                key: r.ruleId,
                label: entity.name,
                leading: <MonitoringEntityCell entity={entity} />,
                value: r.requestCount,
                subLabel: `${r.endpointCount} ${t("monitoring.routing.endpointsShort")}`,
                color: colors.entity(r.ruleId || "default"),
              };
            })}
            formatValue={formatCompactNumber}
          />
        </ChartCard>

        <ChartCard
          title={t("monitoring.routing.charts.callMapping")}
          helpText={t("monitoring.routing.charts.callMappingHelp")}
          loading={loading}
          empty={mappings.length === 0}
        >
          <HorizontalBarChart
            showRank
            showShare
            items={mappings.map((m) => {
              const source = dir.resolveCallModel(m.callModelId);
              const target = dir.resolveModel(m.modelId, m.modelName, m.providerId);
              return {
                key: `${m.callModelId}->${m.providerId}/${m.modelId}`,
                label: `${source.name} → ${target.name}`,
                leading: (
                  <div className="grid min-w-0 grid-cols-1 gap-1.5 sm:grid-cols-[minmax(0,184px)_56px_minmax(0,1fr)] sm:items-center">
                    <div className="min-w-0">
                      <MonitoringModelCell entity={source} />
                    </div>
                    <div className="hidden items-center justify-center sm:flex" aria-hidden="true">
                      <ArrowRight className="size-4 text-muted-foreground/75" />
                    </div>
                    <div className="min-w-0">
                      <MonitoringModelCell entity={target} />
                    </div>
                  </div>
                ),
                value: m.requestCount,
                color: colors.entity(`${m.providerId}/${m.modelId}`),
              };
            })}
            formatValue={formatCompactNumber}
          />
        </ChartCard>

        <ChartCard
          title={t("monitoring.routing.charts.providerLoad")}
          helpText={t("monitoring.routing.charts.providerLoadHelp")}
          loading={loading}
          empty={providerStats.length === 0}
        >
          <HorizontalBarChart
            showRank
            showShare
            items={providerStats.map((p) => {
              const entity = dir.resolveProvider(p.providerId, p.providerName);
              return {
                key: p.providerId,
                label: entity.name,
                leading: <MonitoringEntityCell entity={entity} />,
                value: p.requestCount,
                subLabel: `${t("monitoring.errorsLabel")} ${p.errorCount}`,
                color: colors.entity(p.providerId),
              };
            })}
            formatValue={formatCompactNumber}
          />
        </ChartCard>

        <ChartCard
          title={t("monitoring.routing.charts.providerSuccess")}
          helpText={t("monitoring.routing.charts.providerSuccessHelp")}
          loading={loading}
          empty={providerStats.length === 0}
        >
          <HorizontalBarChart
            maxValue={100}
            items={providerStats.map((p) => {
              const entity = dir.resolveProvider(p.providerId, p.providerName);
              return {
                key: p.providerId,
                label: entity.name,
                leading: <MonitoringEntityCell entity={entity} />,
                value: p.successRate,
                subLabel: `${formatCompactNumber(p.requestCount)} req`,
                color: colors.successRateColor(p.successRate),
              };
            })}
            formatValue={(v) => `${v.toFixed(2)}%`}
          />
        </ChartCard>
      </SectionGroup>

      <SectionGroup
        title={t("monitoring.routing.sections.protocolTitle")}
        subtitle={t("monitoring.routing.sections.protocolSub")}
        columns={2}
      >
        <ChartCard
          title={t("monitoring.routing.charts.streamSplit")}
          helpText={t("monitoring.routing.charts.streamSplitHelp")}
          loading={loading}
          empty={streamSplit.streamCount + streamSplit.nonStreamCount === 0}
        >
          <DonutChart
            slices={[
              {
                key: "stream",
                label: t("monitoring.routing.streamSse"),
                value: streamSplit.streamCount,
                color: colors.token("blue"),
              },
              {
                key: "non_stream",
                label: t("monitoring.routing.nonStreamJson"),
                value: streamSplit.nonStreamCount,
                color: colors.token("teal"),
              },
            ]}
            centerLabel={t("monitoring.routing.charts.streamCenter")}
            formatValue={formatCompactNumber}
          />
        </ChartCard>

        <ChartCard
          title={t("monitoring.routing.charts.attemptDist")}
          helpText={t("monitoring.routing.charts.attemptDistHelp")}
          loading={loading}
          empty={!hasRouting}
        >
          <DonutChart
            slices={attemptDist.map((a, idx) => ({
              key: a.name,
              label: a.name,
              value: a.count,
              color:
                idx === 0
                  ? colors.token("emerald")
                  : idx === 1
                    ? colors.token("amber")
                    : colors.token("rose"),
            }))}
            centerLabel={t("monitoring.routing.charts.attemptsCenter")}
            formatValue={formatCompactNumber}
          />
        </ChartCard>

        <ChartCard
          title={t("monitoring.routing.charts.finishReason")}
          helpText={t("monitoring.routing.charts.finishReasonHelp")}
          loading={loading}
          empty={finishReasons.length === 0}
        >
          <DonutChart
            slices={finishReasons.map((r) => ({
              key: r.name,
              label: r.name,
              value: r.count,
              color: colors.entity(`reason-${r.name}`),
            }))}
            centerLabel={t("monitoring.routing.charts.finishCenter")}
            formatValue={formatCompactNumber}
          />
        </ChartCard>

        <ChartCard
          title={t("monitoring.routing.charts.tokenSource")}
          helpText={t("monitoring.routing.charts.tokenSourceHelp")}
          loading={loading}
          empty={tokenSources.length === 0}
        >
          <DonutChart
            slices={tokenSources.map((src) => ({
              key: src.name,
              label:
                src.name === "upstream_usage"
                  ? t("monitoring.routing.sourceUpstream")
                  : src.name === "fallback_estimated"
                    ? t("monitoring.routing.sourceEstimated")
                    : src.name,
              value: src.count,
              color:
                src.name === "upstream_usage"
                  ? colors.token("emerald")
                  : src.name === "fallback_estimated"
                    ? colors.token("amber")
                    : colors.token("rose"),
            }))}
            centerLabel={t("monitoring.routing.charts.sourceCenter")}
            formatValue={formatCompactNumber}
          />
        </ChartCard>
      </SectionGroup>
    </div>
  );
}
