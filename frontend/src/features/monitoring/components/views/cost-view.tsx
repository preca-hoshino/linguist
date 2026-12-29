import { useState } from "react";
import { Calculator, CheckCircle2, Receipt, Wallet } from "lucide-react";
import { useTranslation } from "react-i18next";
import type { ModelType } from "@/features/catalog/types";
import { currencyFlag } from "@/lib/currency";
import {
  fetchCostMonitoring,
  formatCompactNumber,
  formatMoney,
  type MonitoringQueryParams,
} from "../../api";
import { useMonitoringColors } from "../../palette";
import type { CostMonitoringResponse } from "../../types";
import { useScopedMonitoringData } from "../../use-scoped-monitoring-data";
import { ChartCard } from "../chart-card";
import { DonutChart } from "../charts/donut-chart";
import { HorizontalBarChart } from "../charts/horizontal-bar-chart";
import { LineAreaChart } from "../charts/line-area-chart";
import { StackedBarChart } from "../charts/stacked-bar-chart";
import { MonitoringEntityCell, MonitoringModelCell, useMonitoringDirectory } from "../entity-link";
import { ModelTypeFilterSelect } from "../model-type-filter-select";
import { SectionGroup } from "../section-group";
import { StatKpiCard } from "../stat-kpi-card";

interface CostViewProps {
  data: CostMonitoringResponse | null;
  loading: boolean;
  queryParams: MonitoringQueryParams;
  autoRefresh: boolean;
  pollIntervalMs: number;
}

const SYNC_ID = "monitoring-cost";

export function CostView({
  data,
  loading,
  queryParams,
  autoRefresh,
  pollIntervalMs,
}: CostViewProps) {
  const { t } = useTranslation();
  const colors = useMonitoringColors();
  const dir = useMonitoringDirectory(data?.meta);
  const [perReqModelType, setPerReqModelType] = useState<ModelType | "">("");

  const perReqScoped = useScopedMonitoringData({
    modelType: perReqModelType,
    baseData: data,
    baseLoading: loading,
    queryParams,
    autoRefresh,
    pollIntervalMs,
    fetcher: fetchCostMonitoring,
  });

  const buckets = data?.buckets ?? [];
  const perReqBuckets = perReqScoped.data?.buckets ?? [];
  const hasPerReqCost = perReqBuckets.some((b) => b.totalAmount > 0);
  const currency = data?.currency ?? null;
  const summary = data?.summary;
  const comp = data?.componentTotals;
  const seriesKeys = data?.seriesKeys ?? [];
  const projSeriesKeys = data?.projectSeriesKeys ?? [];
  const rankByProject = data?.rankByProject ?? [];
  const rankByModel = data?.rankByModel ?? [];
  const rankByProvider = data?.rankByProvider ?? [];
  const billingStatus = data?.billingStatusCounts ?? [];
  const modelUnitCosts = (data?.detailRows ?? [])
    .filter((row) => row.groupBy === "model" && row.costPer1mTokens > 0)
    .sort((a, b) => b.costPer1mTokens - a.costPer1mTokens)
    .slice(0, 10);

  const hasCost = buckets.some((b) => b.totalAmount > 0);
  const fmtCost = (v: number) => formatMoney(v, currency);
  const currencyTotals = Array.isArray(summary?.currencyTotals) ? summary.currencyTotals : [];
  const rawCurrenciesSub = currencyTotals.length
    ? currencyTotals.map((c) => formatMoney(c.amount, c.currency)).join(" · ")
    : "—";
  const coverageRate = summary?.coverageRate ?? 0;
  const flag = currency ? currencyFlag(currency) : "";

  return (
    <div className="space-y-6">
      {data && !data.fxComplete ? (
        <div role="alert" className="rounded-lg border border-amber-500/30 bg-amber-500/10 px-4 py-3 text-sm text-amber-700 dark:text-amber-300">
          {t("monitoring.fx.partialCost", { amounts: data.fxMissing.map((item) => formatMoney(item.amount, item.currency)).join(" · ") || "—" })}
        </div>
      ) : null}
      <div className="grid grid-cols-1 gap-4 sm:grid-cols-2 lg:grid-cols-4">
        <StatKpiCard
          loading={loading}
          title={t("monitoring.cost.kpi.totalCost")}
          prefix={
            currency ? (
              <span className="inline-flex items-center gap-1 text-base font-semibold text-muted-foreground">
                {flag ? <span aria-hidden="true">{flag}</span> : null}
                <span className="mono">{currency}</span>
              </span>
            ) : undefined
          }
          value={summary?.totalAmount == null ? "—" : currency ? summary.totalAmount.toFixed(2) : fmtCost(summary.totalAmount)}
          exactValue={summary?.totalAmount == null ? undefined : fmtCost(summary.totalAmount)}
          subValue={t("monitoring.cost.kpi.rawCurrencies", { raw: rawCurrenciesSub })}
          helpText={t("monitoring.cost.kpi.totalCostHelp")}
          icon={<Wallet className="size-4" />}
        />
        <StatKpiCard
          loading={loading}
          title={t("monitoring.cost.kpi.per1m")}
          value={summary?.costPer1mTokens == null ? "—" : fmtCost(summary.costPer1mTokens)}
          subValue={t("monitoring.cost.kpi.per1mSub")}
          helpText={t("monitoring.cost.kpi.per1mHelp")}
          icon={<Calculator className="size-4" />}
        />
        <StatKpiCard
          loading={loading}
          title={t("monitoring.cost.kpi.avgPerReq")}
          value={summary?.avgCostPerRequest == null ? "—" : fmtCost(summary.avgCostPerRequest)}
          subValue={t("monitoring.cost.kpi.pricedCount", {
            total: formatCompactNumber(summary?.pricedCount ?? 0),
          })}
          helpText={t("monitoring.cost.kpi.avgPerReqHelp")}
          icon={<Receipt className="size-4" />}
        />
        <StatKpiCard
          loading={loading}
          title={t("monitoring.cost.kpi.coverage")}
          value={coverageRate.toFixed(1)}
          unit="%"
          progress={{
            value: coverageRate,
            tone: (summary?.scriptErrorCount ?? 0) > 0 ? "amber" : "green",
            leftLabel: `${t("monitoring.cost.kpi.unpriced")} ${summary?.unpricedCount ?? 0}`,
            rightLabel: `${t("monitoring.cost.kpi.scriptErrors")} ${summary?.scriptErrorCount ?? 0}`,
          }}
          helpText={t("monitoring.cost.kpi.coverageHelp")}
          tone={(summary?.scriptErrorCount ?? 0) > 0 ? "amber" : "default"}
          icon={<CheckCircle2 className="size-4" />}
        />
      </div>

      <ChartCard
        fullWidth
        title={t("monitoring.cost.heroTitle")}
        helpText={t("monitoring.cost.heroHelp")}
        loading={loading}
        empty={!hasCost}
      >
        <StackedBarChart
          height={250}
          syncId={SYNC_ID}
          data={buckets.map((b) => ({
            label: b.label,
            values: {
              input: b.inputAmount,
              output: b.outputAmount,
              cacheRead: b.cacheReadAmount,
              cacheWrite: b.cacheWriteAmount,
              other: b.otherAmount,
            },
          }))}
          series={[
            { key: "input", label: t("monitoring.cost.series.input"), color: colors.token("blue") },
            { key: "output", label: t("monitoring.cost.series.output"), color: colors.token("teal") },
            { key: "cacheRead", label: t("monitoring.cost.series.cacheRead"), color: colors.token("indigo") },
            { key: "cacheWrite", label: t("monitoring.cost.series.cacheWrite"), color: colors.token("amber") },
            { key: "other", label: t("monitoring.cost.series.other"), color: colors.token("neutral") },
          ]}
          formatValue={fmtCost}
        />
      </ChartCard>

      <SectionGroup
        title={t("monitoring.cost.sections.trendsTitle")}
        subtitle={t("monitoring.cost.sections.trendsSub")}
        columns={2}
      >
        <ChartCard
          title={t("monitoring.cost.charts.byProjectTrend")}
          loading={loading}
          empty={!hasCost || projSeriesKeys.length === 0}
        >
          <StackedBarChart
            syncId={SYNC_ID}
            data={buckets.map((b) => ({ label: b.label, values: b.byProject }))}
            series={projSeriesKeys.map((s) => ({
              key: s.key,
              label: s.name,
              color: colors.entity(s.key),
            }))}
            formatValue={fmtCost}
          />
        </ChartCard>

        <ChartCard
          title={t("monitoring.cost.charts.byModelTrend")}
          loading={loading}
          empty={!hasCost || seriesKeys.length === 0}
        >
          <StackedBarChart
            syncId={SYNC_ID}
            data={buckets.map((b) => ({ label: b.label, values: b.byModel }))}
            series={seriesKeys.map((s) => ({
              key: s.key,
              label: s.name,
              color: colors.entity(s.key),
            }))}
            formatValue={fmtCost}
          />
        </ChartCard>
      </SectionGroup>

      <SectionGroup
        title={t("monitoring.cost.sections.structureTitle")}
        subtitle={t("monitoring.cost.sections.structureSub")}
        columns={2}
      >
        <ChartCard
          title={t("monitoring.cost.charts.per1mTrend")}
          helpText={t("monitoring.cost.charts.per1mTrendHelp")}
          loading={loading}
          empty={!hasCost}
        >
          <LineAreaChart
            syncId={SYNC_ID}
            data={buckets.map((b) => ({
              label: b.label,
              values: { per1m: b.costPer1mTokens },
            }))}
            series={[
              {
                key: "per1m",
                label: t("monitoring.cost.kpi.per1m"),
                color: colors.token("blue"),
                area: true,
              },
            ]}
            formatValue={fmtCost}
          />
        </ChartCard>

        <ChartCard
          title={t("monitoring.cost.charts.perReqTrend")}
          helpText={t("monitoring.cost.charts.perReqTrendHelp")}
          loading={perReqScoped.loading}
          empty={!hasPerReqCost}
          controls={
            <ModelTypeFilterSelect value={perReqModelType} onChange={setPerReqModelType} />
          }
        >
          <LineAreaChart
            syncId={SYNC_ID}
            data={perReqBuckets.map((b) => ({
              label: b.label,
              values: { perReq: b.avgCostPerRequest },
            }))}
            series={[
              {
                key: "perReq",
                label: t("monitoring.cost.kpi.avgPerReq"),
                color: colors.token("amber"),
                area: true,
              },
            ]}
            formatValue={fmtCost}
          />
        </ChartCard>

        <ChartCard
          title={t("monitoring.cost.charts.componentDonut")}
          loading={loading}
          empty={!hasCost}
        >
          <DonutChart
            slices={[
              { key: "input", label: t("monitoring.cost.series.input"), value: comp?.inputAmount ?? 0, color: colors.token("blue") },
              { key: "output", label: t("monitoring.cost.series.output"), value: comp?.outputAmount ?? 0, color: colors.token("teal") },
              {
                key: "cacheRead",
                label: t("monitoring.cost.series.cacheRead"),
                value: comp?.cacheReadAmount ?? 0,
                color: colors.token("indigo"),
              },
              {
                key: "cacheWrite",
                label: t("monitoring.cost.series.cacheWrite"),
                value: comp?.cacheWriteAmount ?? 0,
                color: colors.token("amber"),
              },
              { key: "other", label: t("monitoring.cost.series.other"), value: comp?.otherAmount ?? 0, color: colors.token("neutral") },
            ]}
            centerLabel={t("monitoring.cost.charts.componentCenter")}
            formatValue={fmtCost}
          />
        </ChartCard>

        <ChartCard
          title={t("monitoring.cost.charts.billingStatus")}
          helpText={t("monitoring.cost.charts.billingStatusHelp")}
          loading={loading}
          empty={billingStatus.length === 0}
        >
          <DonutChart
            slices={billingStatus.map((s) => ({
              key: s.name,
              label:
                s.name === "priced"
                  ? t("monitoring.cost.status.priced")
                  : s.name === "unpriced"
                    ? t("monitoring.cost.status.unpriced")
                    : s.name === "script_error"
                      ? t("monitoring.cost.status.scriptError")
                      : s.name,
              value: s.count,
              color:
                s.name === "priced"
                  ? colors.token("emerald")
                  : s.name === "unpriced"
                    ? colors.token("neutral")
                    : s.name === "script_error"
                      ? colors.token("rose")
                      : colors.token("amber"),
            }))}
            centerLabel={t("monitoring.cost.charts.statusCenter")}
            formatValue={formatCompactNumber}
          />
        </ChartCard>
      </SectionGroup>

      <SectionGroup
        title={t("monitoring.cost.sections.rankTitle")}
        subtitle={t("monitoring.cost.sections.rankSub")}
        columns={2}
      >
        <ChartCard
          title={t("monitoring.cost.charts.topProjects")}
          loading={loading}
          empty={rankByProject.length === 0}
        >
          <HorizontalBarChart
            showRank
            showShare
            items={rankByProject.map((item) => {
              const entity = dir.resolveProject(item.id, item.name);
              return {
                key: item.id,
                label: entity.name,
                leading: <MonitoringEntityCell entity={entity} />,
                value: item.amount,
                subLabel:
                  item.unpricedCount > 0
                    ? `${item.unpricedCount} ${t("monitoring.cost.kpi.unpriced")}`
                    : `${formatCompactNumber(item.requestCount)} req`,
                color: colors.entity(item.id),
              };
            })}
            formatValue={fmtCost}
          />
        </ChartCard>

        <ChartCard
          title={t("monitoring.cost.charts.topModels")}
          loading={loading}
          empty={rankByModel.length === 0}
        >
          <HorizontalBarChart
            showRank
            showShare
            items={rankByModel.map((item) => {
              const entity = dir.resolveModel(item.id, item.name);
              return {
                key: item.id,
                label: entity.name,
                leading: <MonitoringModelCell entity={entity} />,
                value: item.amount,
                subLabel:
                  item.unpricedCount > 0
                    ? `${item.unpricedCount} ${t("monitoring.cost.kpi.unpriced")}`
                    : `${formatCompactNumber(item.requestCount)} req`,
                color: colors.entity(item.id),
              };
            })}
            formatValue={fmtCost}
          />
        </ChartCard>

        <ChartCard
          title={t("monitoring.cost.charts.topProviders")}
          loading={loading}
          empty={rankByProvider.length === 0}
        >
          <HorizontalBarChart
            showRank
            showShare
            items={rankByProvider.map((item) => {
              const entity = dir.resolveProvider(item.id, item.name);
              return {
                key: item.id,
                label: entity.name,
                leading: <MonitoringEntityCell entity={entity} />,
                value: item.amount,
                subLabel: `${formatCompactNumber(item.requestCount)} req`,
                color: colors.entity(item.id),
              };
            })}
            formatValue={fmtCost}
          />
        </ChartCard>

        <ChartCard
          title={t("monitoring.cost.charts.modelUnitCost")}
          helpText={t("monitoring.cost.charts.modelUnitCostHelp")}
          loading={loading}
          empty={modelUnitCosts.length === 0}
        >
          <HorizontalBarChart
            showRank
            items={modelUnitCosts.map((item) => {
              const entity = dir.resolveModel(item.id, item.name);
              return {
                key: item.id,
                label: entity.name,
                leading: <MonitoringModelCell entity={entity} />,
                value: item.costPer1mTokens,
                subLabel: `${fmtCost(item.totalAmount)} · ${formatCompactNumber(item.requestCount)} req`,
                color: colors.entity(item.id),
              };
            })}
            formatValue={fmtCost}
          />
        </ChartCard>
      </SectionGroup>
    </div>
  );
}
