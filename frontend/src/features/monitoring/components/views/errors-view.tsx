import { useState } from "react";
import { AlertTriangle, Ban, ServerCrash, ShieldAlert } from "lucide-react";
import { useTranslation } from "react-i18next";
import { Link } from "react-router";
import type { ModelType } from "@/features/catalog/types";
import { LobeIcon } from "@/components/lobe-icon";
import { Button } from "@/components/ui/button";
import { cn } from "@/lib/utils";
import {
  fetchErrorsMonitoring,
  formatCompactNumber,
  formatMs,
  type MonitoringQueryParams,
} from "../../api";
import { useMonitoringColors } from "../../palette";
import type { ErrorsMonitoringResponse } from "../../types";
import { useScopedMonitoringData } from "../../use-scoped-monitoring-data";
import { ChartCard } from "../chart-card";
import { ComboChart } from "../charts/combo-chart";
import { DonutChart } from "../charts/donut-chart";
import { HorizontalBarChart } from "../charts/horizontal-bar-chart";
import { LineAreaChart } from "../charts/line-area-chart";
import { StackedBarChart } from "../charts/stacked-bar-chart";
import { MonitoringEntityCell, MonitoringModelCell, useMonitoringDirectory } from "../entity-link";
import { ModelTypeFilterSelect } from "../model-type-filter-select";
import { SectionGroup } from "../section-group";
import { StatKpiCard } from "../stat-kpi-card";

interface ErrorsViewProps {
  data: ErrorsMonitoringResponse | null;
  loading: boolean;
  queryParams: MonitoringQueryParams;
  autoRefresh: boolean;
  pollIntervalMs: number;
}

const SYNC_ID = "monitoring-errors";

function statusBadgeClass(code: number): string {
  if (code === 429) {
    return "border-amber-500/35 bg-amber-500/12 text-amber-600 dark:text-amber-400";
  }
  if (code >= 500 || code < 200) {
    return "border-rose-500/35 bg-rose-500/12 text-rose-600 dark:text-rose-400";
  }
  return "border-indigo-500/35 bg-indigo-500/12 text-indigo-600 dark:text-indigo-400";
}

export function ErrorsView({
  data,
  loading,
  queryParams,
  autoRefresh,
  pollIntervalMs,
}: ErrorsViewProps) {
  const { t } = useTranslation();
  const colors = useMonitoringColors();
  const dir = useMonitoringDirectory(data?.meta);
  const [durModelType, setDurModelType] = useState<ModelType | "">("");

  const durScoped = useScopedMonitoringData({
    modelType: durModelType,
    baseData: data,
    baseLoading: loading,
    queryParams,
    autoRefresh,
    pollIntervalMs,
    fetcher: fetchErrorsMonitoring,
  });

  const summary = data?.summary;
  const buckets = data?.buckets ?? [];
  const durBuckets = durScoped.data?.buckets ?? [];
  const hasDurErrors = (durScoped.data?.summary.totalErrors ?? 0) > 0;
  const byProvider = data?.byProvider ?? [];
  const byModel = data?.byModel ?? [];
  const byProject = data?.byProject ?? [];
  const statusBreakdown = data?.statusBreakdown ?? [];
  const errorDetails = data?.errorDetails ?? [];
  const hasErrors = (summary?.totalErrors ?? 0) > 0;
  const errorRate = summary?.errorRate ?? 0;

  return (
    <div className="space-y-6">
      <div className="grid grid-cols-1 gap-4 sm:grid-cols-2 lg:grid-cols-4">
        <StatKpiCard
          loading={loading}
          title={t("monitoring.errors.kpi.totalErrors")}
          value={formatCompactNumber(summary?.totalErrors ?? 0)}
          exactValue={`${(summary?.totalErrors ?? 0).toLocaleString("en-US")} req`}
          subValue={t("monitoring.errors.kpi.totalReqsSub", {
            total: formatCompactNumber(summary?.totalRequests ?? 0),
          })}
          helpText={t("monitoring.errors.kpi.totalErrorsHelp")}
          tone={hasErrors ? "red" : "green"}
          icon={<AlertTriangle className="size-4" />}
        />
        <StatKpiCard
          loading={loading}
          title={t("monitoring.errors.kpi.errorRate")}
          value={errorRate.toFixed(2)}
          unit="%"
          progress={{
            value: Math.min(100, errorRate),
            tone: errorRate >= 5 ? "red" : errorRate > 0 ? "amber" : "green",
            leftLabel: t("monitoring.errors.kpi.rateLeft"),
          }}
          helpText={t("monitoring.errors.kpi.errorRateHelp")}
          tone={errorRate >= 5 ? "red" : errorRate > 0 ? "amber" : "green"}
          icon={<ShieldAlert className="size-4" />}
        />
        <StatKpiCard
          loading={loading}
          title={t("monitoring.errors.kpi.rateLimit")}
          value={formatCompactNumber(summary?.rateLimitCount ?? 0)}
          exactValue={`${(summary?.rateLimitCount ?? 0).toLocaleString("en-US")} req`}
          subValue={t("monitoring.errors.kpi.rateLimitSub", {
            rate: (summary?.rateLimitRate ?? 0).toFixed(2),
          })}
          helpText={t("monitoring.errors.kpi.rateLimitHelp")}
          tone={(summary?.rateLimitCount ?? 0) > 0 ? "amber" : "green"}
          icon={<Ban className="size-4" />}
        />
        <StatKpiCard
          loading={loading}
          title={t("monitoring.errors.kpi.upstreamAndSse")}
          value={formatCompactNumber(summary?.timeoutOr5xxCount ?? 0)}
          exactValue={`${(summary?.timeoutOr5xxCount ?? 0).toLocaleString("en-US")} req`}
          splitItems={[
            {
              label: t("monitoring.errors.kpi.share5xx"),
              value: `${(summary?.timeoutOr5xxRate ?? 0).toFixed(2)}%`,
            },
            {
              label: t("monitoring.errors.kpi.sseInterrupted"),
              value: formatCompactNumber(summary?.sseInterruptedCount ?? 0),
            },
          ]}
          helpText={t("monitoring.errors.kpi.upstreamAndSseHelp")}
          tone={(summary?.timeoutOr5xxCount ?? 0) > 0 ? "red" : "green"}
          icon={<ServerCrash className="size-4" />}
        />
      </div>

      <ChartCard
        fullWidth
        title={t("monitoring.errors.heroTitle")}
        helpText={t("monitoring.errors.heroHelp")}
        loading={loading}
        empty={buckets.length === 0}
      >
        <ComboChart
          height={250}
          syncId={SYNC_ID}
          lineMax={100}
          data={buckets.map((b) => ({
            label: b.label,
            barValue: b.finalError,
            lineValue: b.errorRate,
          }))}
          barLabel={t("monitoring.errors.series.errorCount")}
          lineLabel={t("monitoring.errors.series.errorRate")}
          barColor={colors.token("amber")}
          lineColor={colors.token("rose")}
          formatBar={formatCompactNumber}
          formatLine={(v) => `${v.toFixed(1)}%`}
        />
      </ChartCard>

      <SectionGroup
        title={t("monitoring.errors.sections.statsTitle")}
        subtitle={t("monitoring.errors.sections.statsSub")}
        columns={2}
      >
        <ChartCard
          title={t("monitoring.errors.charts.codeRate")}
          helpText={t("monitoring.errors.charts.codeRateHelp")}
          loading={loading}
          empty={!hasErrors}
        >
          <StackedBarChart
            syncId={SYNC_ID}
            data={buckets.map((b) => ({
              label: b.label,
              values: {
                s429: b.status429,
                s502: b.status502,
                s4xx: b.status4xxOther,
                s5xx: b.status5xxOther,
              },
            }))}
            series={[
              { key: "s429", label: "429", color: colors.token("amber") },
              { key: "s502", label: "502", color: colors.token("rose") },
              { key: "s4xx", label: "4xx", color: colors.token("indigo") },
              { key: "s5xx", label: "5xx", color: colors.token("pink") },
            ]}
            formatValue={formatCompactNumber}
          />
        </ChartCard>

        <ChartCard
          title={t("monitoring.errors.charts.retryVsFail")}
          helpText={t("monitoring.errors.charts.retryVsFailHelp")}
          loading={loading}
          empty={buckets.every((b) => b.retryRecovered === 0 && b.finalError === 0)}
        >
          <StackedBarChart
            syncId={SYNC_ID}
            data={buckets.map((b) => ({
              label: b.label,
              values: {
                recovered: b.retryRecovered,
                finalErr: b.finalError,
              },
            }))}
            series={[
              {
                key: "recovered",
                label: t("monitoring.errors.series.retryRecovered"),
                color: colors.token("amber"),
              },
              {
                key: "finalErr",
                label: t("monitoring.errors.series.errorCount"),
                color: colors.token("rose"),
              },
            ]}
            formatValue={formatCompactNumber}
          />
        </ChartCard>

        <ChartCard
          title={t("monitoring.errors.charts.avgErrorDuration")}
          helpText={t("monitoring.errors.charts.avgErrorDurationHelp")}
          loading={durScoped.loading}
          empty={!hasDurErrors}
          controls={
            <ModelTypeFilterSelect value={durModelType} onChange={setDurModelType} />
          }
        >
          <LineAreaChart
            syncId={SYNC_ID}
            data={durBuckets.map((b) => ({
              label: b.label,
              values: { dur: b.avgErrorDurationMs },
            }))}
            series={[
              {
                key: "dur",
                label: t("monitoring.errors.series.avgDuration"),
                color: colors.token("rose"),
                area: true,
              },
            ]}
            formatValue={formatMs}
          />
        </ChartCard>

        <ChartCard
          title={t("monitoring.errors.charts.statusDist")}
          helpText={t("monitoring.errors.charts.statusDistHelp")}
          loading={loading}
          empty={statusBreakdown.every((s) => s.count === 0)}
        >
          <DonutChart
            slices={statusBreakdown.map((s) => ({
              key: s.name,
              label: s.name,
              value: s.count,
              color: s.name.includes("429")
                ? colors.token("amber")
                : s.name.includes("502")
                  ? colors.token("rose")
                  : s.name.includes("4xx")
                    ? colors.token("indigo")
                    : colors.token("pink"),
            }))}
            centerLabel={t("monitoring.errors.charts.statusCenter")}
            formatValue={formatCompactNumber}
          />
        </ChartCard>
      </SectionGroup>

      <SectionGroup
        title={t("monitoring.errors.sections.attributionTitle")}
        subtitle={t("monitoring.errors.sections.attributionSub")}
        columns={2}
      >
        <ChartCard
          title={t("monitoring.errors.charts.byProvider")}
          loading={loading}
          empty={byProvider.length === 0}
        >
          <HorizontalBarChart
            showRank
            items={byProvider.map((p) => {
              const entity = dir.resolveProvider(p.id, p.name);
              return {
                key: p.id,
                label: entity.name,
                leading: <MonitoringEntityCell entity={entity} />,
                value: p.errorCount,
                subLabel: `${p.errorRate.toFixed(1)}%`,
                color: colors.token("rose"),
              };
            })}
            formatValue={formatCompactNumber}
          />
        </ChartCard>

        <ChartCard
          title={t("monitoring.errors.charts.byModel")}
          loading={loading}
          empty={byModel.length === 0}
        >
          <HorizontalBarChart
            showRank
            items={byModel.map((m) => {
              const entity = dir.resolveModel(m.id, m.name);
              return {
                key: m.id,
                label: entity.name,
                leading: <MonitoringModelCell entity={entity} />,
                value: m.errorCount,
                subLabel: `${m.errorRate.toFixed(1)}%`,
                color: colors.entity(m.id),
              };
            })}
            formatValue={formatCompactNumber}
          />
        </ChartCard>

        <ChartCard
          title={t("monitoring.errors.charts.byProject")}
          loading={loading}
          empty={byProject.length === 0}
        >
          <HorizontalBarChart
            showRank
            items={byProject.map((p) => {
              const entity = dir.resolveProject(p.id, p.name);
              return {
                key: p.id,
                label: entity.name,
                leading: <MonitoringEntityCell entity={entity} />,
                value: p.errorCount,
                subLabel: `${p.errorRate.toFixed(1)}%`,
                color: colors.token("amber"),
              };
            })}
            formatValue={formatCompactNumber}
          />
        </ChartCard>

        <ChartCard
          title={t("monitoring.errors.charts.topDetails")}
          helpText={t("monitoring.errors.charts.topDetailsHelp")}
          loading={loading}
          empty={errorDetails.length === 0}
        >
          <HorizontalBarChart
            showRank
            showShare
            items={errorDetails.slice(0, 8).map((d, idx) => {
              const model = dir.resolveModel(d.modelId, d.modelName, d.providerId);
              const route = d.routeRuleId ? dir.resolveRoute(d.routeRuleId) : null;
              return {
                key: `${d.providerId}/${d.modelId}/${d.statusCode}/${idx}`,
                label: `${d.statusCode} · ${model.name}`,
                leading: (
                  <div className="min-w-0 space-y-1.5">
                    <div className="flex flex-wrap items-center gap-x-2.5 gap-y-1">
                      <div className="min-w-0 flex-1">
                        <MonitoringModelCell entity={model} />
                      </div>
                      {route ? (
                        route.to ? (
                          <Button
                            variant="ghost"
                            size="sm"
                            className="-mx-1 -my-1 h-auto max-w-36 shrink-0 justify-start px-1.5 py-1 text-start font-normal hover:bg-muted/80"
                            asChild
                          >
                            <Link to={route.to} state="catalog-row">
                              <span className="flex min-w-0 items-center gap-1.5">
                                {route.icon ? (
                                  <LobeIcon slug={route.icon} label={route.name} size={14} />
                                ) : null}
                                <span
                                  className="truncate text-xs font-medium text-muted-foreground"
                                  title={route.name}
                                >
                                  {route.name}
                                </span>
                              </span>
                            </Link>
                          </Button>
                        ) : (
                          <span className="truncate text-xs text-muted-foreground">
                            {route.name}
                          </span>
                        )
                      ) : null}
                    </div>
                    <div className="flex min-w-0 items-center gap-2">
                      <span
                        className={cn(
                          "mono inline-flex h-5 shrink-0 items-center rounded border px-1.5 text-[11px] font-semibold tabular-nums",
                          statusBadgeClass(d.statusCode),
                        )}
                      >
                        {d.statusCode}
                      </span>
                      {d.errorSnippet ? (
                        <p
                          className="mono min-w-0 flex-1 truncate rounded bg-muted/40 px-2 py-1 text-[11px] text-muted-foreground"
                          title={d.errorSnippet}
                        >
                          {d.errorSnippet}
                        </p>
                      ) : null}
                    </div>
                  </div>
                ),
                value: d.count,
                color:
                  d.statusCode === 429
                    ? colors.token("amber")
                    : d.statusCode >= 500
                      ? colors.token("rose")
                      : colors.token("indigo"),
              };
            })}
            formatValue={formatCompactNumber}
          />
        </ChartCard>
      </SectionGroup>
    </div>
  );
}
