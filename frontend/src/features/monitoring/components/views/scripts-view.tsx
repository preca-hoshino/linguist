import { CheckCircle2, Code2, Globe, Timer } from "lucide-react";
import { useTranslation } from "react-i18next";
import { Link } from "react-router";
import { LobeIcon } from "@/components/lobe-icon";
import { ScriptLangIcon } from "@/components/script-lang-icon";
import { Button } from "@/components/ui/button";
import { catalogPath } from "@/features/catalog/navigation";
import { splitScriptSlug } from "@/features/catalog/script-io";
import type { CatalogResource } from "@/features/catalog/types";
import { formatCompactNumber, formatMs } from "../../api";
import { useMonitoringColors } from "../../palette";
import type { ScriptRankItem, ScriptsMonitoringResponse } from "../../types";
import { ChartCard } from "../chart-card";
import { ComboChart } from "../charts/combo-chart";
import { DonutChart } from "../charts/donut-chart";
import { HorizontalBarChart } from "../charts/horizontal-bar-chart";
import { LineAreaChart } from "../charts/line-area-chart";
import { StackedBarChart } from "../charts/stacked-bar-chart";
import { SectionGroup } from "../section-group";
import { StatKpiCard } from "../stat-kpi-card";

interface ScriptsViewProps {
  data: ScriptsMonitoringResponse | null;
  loading: boolean;
}

const SYNC_ID = "monitoring-scripts";

function ownerResourceKind(ownerType: string): CatalogResource | undefined {
  switch (ownerType) {
    case "provider":
      return "providers";
    case "model":
    case "provider_model":
      return "provider-models";
    case "project":
      return "projects";
    case "callModel":
    case "project_model":
      return "project-models";
    case "route":
      return "routes";
    default:
      return undefined;
  }
}

function scriptOwnerUrl(item: ScriptRankItem, tab?: "scripts"): string | undefined {
  const resource = ownerResourceKind(item.ownerType);
  if (!resource || !item.ownerId) return undefined;
  const query: Record<string, string> = { edit: item.ownerId };
  if (tab === "scripts") {
    query.tab = "scripts";
    query.script = item.scriptId;
  }
  if (resource === "provider-models" && item.parentId) {
    query.provider_id = item.parentId;
  }
  if (resource === "project-models" && item.parentId) {
    query.project_id = item.parentId;
  }
  return catalogPath(resource, query);
}

function ScriptRankLeading({ item }: { item: ScriptRankItem }) {
  const parts = splitScriptSlug(item.scriptSlug || item.scriptId);
  const scriptHref = scriptOwnerUrl(item, "scripts");
  const ownerHref = scriptOwnerUrl(item);

  const scriptBody = (
    <div className="flex min-w-0 items-center gap-2.5">
      <ScriptLangIcon ext={parts.ext} size={20} />
      <div className="min-w-0">
        <div className="truncate text-sm font-medium text-foreground" title={item.scriptName}>
          {item.scriptName || item.scriptSlug}
        </div>
        <div
          className="mono truncate text-[11px] text-muted-foreground"
          title={item.scriptSlug || item.scriptName}
        >
          {parts.base || "script"}
          {parts.ext}
        </div>
      </div>
    </div>
  );

  const ownerBody = (
    <div className="flex min-w-0 items-center gap-1.5">
      <LobeIcon slug={item.ownerIcon} label={item.ownerName} size={16} />
      <span className="truncate text-xs font-medium text-foreground/85" title={item.ownerName}>
        {item.ownerName}
      </span>
    </div>
  );

  return (
    <div className="flex min-w-0 items-center justify-between gap-3">
      <div className="min-w-0 flex-1">
        {scriptHref ? (
          <Button
            variant="ghost"
            size="sm"
            className="-mx-1.5 -my-1 h-auto min-w-0 max-w-full justify-start px-1.5 py-1 text-start font-normal hover:bg-muted/80"
            asChild
          >
            <Link to={scriptHref} state="catalog-row">
              {scriptBody}
            </Link>
          </Button>
        ) : (
          scriptBody
        )}
      </div>

      <div className="shrink-0">
        {ownerHref ? (
          <Button
            variant="ghost"
            size="sm"
            className="-mx-1 -my-1 h-auto max-w-36 justify-start px-1.5 py-1 text-start font-normal hover:bg-muted/80"
            asChild
          >
            <Link to={ownerHref} state="catalog-row">
              {ownerBody}
            </Link>
          </Button>
        ) : (
          ownerBody
        )}
      </div>
    </div>
  );
}

export function ScriptsView({ data, loading }: ScriptsViewProps) {
  const { t } = useTranslation();
  const colors = useMonitoringColors();

  const summary = data?.summary;
  const buckets = data?.buckets ?? [];
  const hookKeys = data?.hookSeriesKeys ?? [];
  const byHook = data?.byHook ?? [];
  const byOwnerType = data?.byOwnerType ?? [];
  const decisions = data?.decisions ?? [];
  const errorCategories = data?.errorCategories ?? [];
  const histogram = data?.durationHistogram ?? [];
  const topScripts = data?.topScripts ?? [];
  const slowestScripts = data?.slowestScripts ?? [];

  const hasExecutions = (summary?.totalExecutions ?? 0) > 0;
  const successRate = summary?.successRate ?? 0;

  return (
    <div className="space-y-6">
      <div className="grid grid-cols-1 gap-4 sm:grid-cols-2 lg:grid-cols-4">
        <StatKpiCard
          loading={loading}
          title={t("monitoring.scripts.kpi.executions")}
          value={formatCompactNumber(summary?.totalExecutions ?? 0)}
          exactValue={`${(summary?.totalExecutions ?? 0).toLocaleString("en-US")} calls`}
          subValue={t("monitoring.scripts.kpi.activeScripts", {
            total: summary?.activeScripts ?? 0,
          })}
          helpText={t("monitoring.scripts.kpi.executionsHelp")}
          icon={<Code2 className="size-4" />}
        />
        <StatKpiCard
          loading={loading}
          title={t("monitoring.scripts.kpi.successRate")}
          value={successRate.toFixed(2)}
          unit="%"
          progress={{
            value: Math.min(100, successRate),
            tone: successRate >= 98 ? "green" : successRate >= 90 ? "amber" : "red",
            leftLabel: `${t("monitoring.scripts.kpi.completed")} ${formatCompactNumber(summary?.completedCount ?? 0)}`,
            rightLabel: `${t("monitoring.scripts.kpi.failed")} ${formatCompactNumber(summary?.failedCount ?? 0)}`,
          }}
          helpText={t("monitoring.scripts.kpi.successRateHelp")}
          tone={(summary?.failedCount ?? 0) > 0 && successRate < 95 ? "amber" : "green"}
          icon={<CheckCircle2 className="size-4" />}
        />
        <StatKpiCard
          loading={loading}
          title={t("monitoring.scripts.kpi.duration")}
          value={formatMs(summary?.durationP50 ?? 0)}
          splitItems={[
            { label: "P90", value: formatMs(summary?.durationP90 ?? 0) },
            { label: "P99", value: formatMs(summary?.durationP99 ?? 0) },
          ]}
          helpText={t("monitoring.scripts.kpi.durationHelp")}
          icon={<Timer className="size-4" />}
        />
        <StatKpiCard
          loading={loading}
          title={t("monitoring.scripts.kpi.sandboxHttp")}
          value={formatCompactNumber(summary?.httpCalls ?? 0)}
          exactValue={`${(summary?.httpCalls ?? 0).toLocaleString("en-US")} http calls`}
          splitItems={[
            {
              label: t("monitoring.scripts.kpi.httpCache"),
              value: formatCompactNumber(summary?.httpCacheHits ?? 0),
            },
            {
              label: t("monitoring.scripts.kpi.blockedOrRejected"),
              value: formatCompactNumber(
                (summary?.httpSsrfBlocked ?? 0) + (summary?.admissionRejected ?? 0),
              ),
            },
          ]}
          helpText={t("monitoring.scripts.kpi.sandboxHttpHelp")}
          icon={<Globe className="size-4" />}
        />
      </div>

      <ChartCard
        fullWidth
        title={t("monitoring.scripts.heroTitle")}
        helpText={t("monitoring.scripts.heroHelp")}
        loading={loading}
        empty={buckets.length === 0 || !hasExecutions}
      >
        <ComboChart
          height={250}
          syncId={SYNC_ID}
          lineMax={100}
          data={buckets.map((b) => ({
            label: b.label,
            barValue: b.executions,
            lineValue: b.errorRate,
          }))}
          barLabel={t("monitoring.scripts.series.executions")}
          lineLabel={t("monitoring.scripts.series.errorRate")}
          barColor={colors.token("indigo")}
          lineColor={colors.token("rose")}
          formatBar={formatCompactNumber}
          formatLine={(v) => `${v.toFixed(1)}%`}
        />
      </ChartCard>

      <SectionGroup
        title={t("monitoring.scripts.sections.trendsTitle")}
        subtitle={t("monitoring.scripts.sections.trendsSub")}
        columns={2}
      >
        <ChartCard
          title={t("monitoring.scripts.charts.hookTrend")}
          helpText={t("monitoring.scripts.charts.hookTrendHelp")}
          loading={loading}
          empty={!hasExecutions || hookKeys.length === 0}
        >
          <StackedBarChart
            syncId={SYNC_ID}
            data={buckets.map((b) => ({ label: b.label, values: b.hookCounts }))}
            series={hookKeys.map((k) => ({
              key: k,
              label: k,
              color: colors.entity(`hook-${k}`),
            }))}
            formatValue={formatCompactNumber}
          />
        </ChartCard>

        <ChartCard
          title={t("monitoring.scripts.charts.statusTrend")}
          helpText={t("monitoring.scripts.charts.statusTrendHelp")}
          loading={loading}
          empty={!hasExecutions}
        >
          <StackedBarChart
            syncId={SYNC_ID}
            data={buckets.map((b) => ({
              label: b.label,
              values: { completed: b.completed, failed: b.failed },
            }))}
            series={[
              {
                key: "completed",
                label: t("monitoring.scripts.kpi.completed"),
                color: colors.token("emerald"),
              },
              {
                key: "failed",
                label: t("monitoring.scripts.kpi.failed"),
                color: colors.token("rose"),
              },
            ]}
            formatValue={formatCompactNumber}
          />
        </ChartCard>
      </SectionGroup>

      <SectionGroup
        title={t("monitoring.scripts.sections.latencyTitle")}
        subtitle={t("monitoring.scripts.sections.latencySub")}
        columns={2}
      >
        <ChartCard
          title={t("monitoring.scripts.charts.durationPercentiles")}
          helpText={t("monitoring.scripts.charts.durationPercentilesHelp")}
          loading={loading}
          empty={!hasExecutions}
        >
          <LineAreaChart
            syncId={SYNC_ID}
            data={buckets.map((b) => ({
              label: b.label,
              values: {
                p99: b.durationP99,
                p90: b.durationP90,
                p50: b.durationP50,
                avg: b.avgDurationMs,
              },
            }))}
            series={[
              { key: "p99", label: "P99", color: colors.token("rose"), dashed: true },
              { key: "p90", label: "P90", color: colors.token("indigo") },
              { key: "p50", label: "P50", color: colors.token("teal") },
              { key: "avg", label: "AVG", color: colors.token("blue"), area: true },
            ]}
            formatValue={formatMs}
          />
        </ChartCard>

        <ChartCard
          title={t("monitoring.scripts.charts.durationHist")}
          helpText={t("monitoring.scripts.charts.durationHistHelp")}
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
                label: t("monitoring.scripts.series.executions"),
                color: colors.token("blue"),
              },
            ]}
            formatValue={formatCompactNumber}
          />
        </ChartCard>
      </SectionGroup>

      <SectionGroup
        title={t("monitoring.scripts.sections.distTitle")}
        subtitle={t("monitoring.scripts.sections.distSub")}
        columns={2}
      >
        <ChartCard
          title={t("monitoring.scripts.charts.byHook")}
          loading={loading}
          empty={byHook.length === 0}
        >
          <DonutChart
            slices={byHook.map((h) => ({
              key: h.name,
              label: h.name,
              value: h.count,
              color: colors.entity(`hook-${h.name}`),
            }))}
            centerLabel={t("monitoring.scripts.charts.hookCenter")}
            formatValue={formatCompactNumber}
          />
        </ChartCard>

        <ChartCard
          title={t("monitoring.scripts.charts.byOwnerType")}
          loading={loading}
          empty={byOwnerType.length === 0}
        >
          <DonutChart
            slices={byOwnerType.map((o) => ({
              key: o.name,
              label: o.name,
              value: o.count,
              color: colors.entity(`owner-${o.name}`),
            }))}
            centerLabel={t("monitoring.scripts.charts.ownerCenter")}
            formatValue={formatCompactNumber}
          />
        </ChartCard>

        <ChartCard
          title={t("monitoring.scripts.charts.decisions")}
          loading={loading}
          empty={decisions.length === 0}
        >
          <DonutChart
            slices={decisions.map((d) => ({
              key: d.name,
              label: d.name,
              value: d.count,
              color:
                d.name === "deny" || d.name === "block"
                  ? colors.token("rose")
                  : d.name === "reroute"
                    ? colors.token("amber")
                    : d.name === "allow"
                      ? colors.token("emerald")
                      : colors.entity(`dec-${d.name}`),
            }))}
            centerLabel={t("monitoring.scripts.charts.decisionCenter")}
            formatValue={formatCompactNumber}
          />
        </ChartCard>

        <ChartCard
          title={t("monitoring.scripts.charts.errorCategories")}
          loading={loading}
          empty={errorCategories.length === 0}
        >
          <DonutChart
            slices={errorCategories.map((e) => ({
              key: e.name,
              label: e.name,
              value: e.count,
              color: colors.entity(`err-${e.name}`),
            }))}
            centerLabel={t("monitoring.scripts.charts.errorCenter")}
            formatValue={formatCompactNumber}
          />
        </ChartCard>
      </SectionGroup>

      <SectionGroup
        title={t("monitoring.scripts.sections.rankTitle")}
        subtitle={t("monitoring.scripts.sections.rankSub")}
        columns={2}
      >
        <ChartCard
          title={t("monitoring.scripts.charts.topScripts")}
          helpText={t("monitoring.scripts.charts.topScriptsHelp")}
          loading={loading}
          empty={topScripts.length === 0}
        >
          <HorizontalBarChart
            showRank
            showShare
            items={topScripts.map((item) => ({
              key: item.scriptId,
              label: item.scriptName,
              leading: <ScriptRankLeading item={item} />,
              value: item.executions,
              subLabel: `${item.successRate.toFixed(1)}%`,
              color: colors.entity(item.scriptId),
            }))}
            formatValue={formatCompactNumber}
          />
        </ChartCard>

        <ChartCard
          title={t("monitoring.scripts.charts.slowestScripts")}
          helpText={t("monitoring.scripts.charts.slowestScriptsHelp")}
          loading={loading}
          empty={slowestScripts.length === 0}
        >
          <HorizontalBarChart
            showRank
            items={slowestScripts.map((item) => ({
              key: item.scriptId,
              label: item.scriptName,
              leading: <ScriptRankLeading item={item} />,
              value: item.avgDurationMs,
              subLabel: `P90 ${formatMs(item.p90DurationMs)}`,
              color: colors.token("amber"),
            }))}
            formatValue={formatMs}
          />
        </ChartCard>
      </SectionGroup>
    </div>
  );
}
