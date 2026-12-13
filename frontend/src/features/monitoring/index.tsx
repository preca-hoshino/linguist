import { memo, useCallback, useMemo, useState } from "react";
import { useSearchParams } from "react-router";
import { useTranslation } from "react-i18next";
import { usePreferences } from "@/context/preferences-provider";
import { useErrorToast } from "@/hooks/use-error-toast";
import { useRealtimeSubscription } from "@/hooks/use-realtime-subscription";
import { dateRangeBounds, isDateRangeLive, parseLocalDate } from "@/lib/date-range";
import { GithubLink } from "@/components/github-link";
import { LanguageSwitch } from "@/components/language-switch";
import { Header } from "@/components/layout/header";
import { Main } from "@/components/layout/main";
import { ProfileDropdown } from "@/components/profile-dropdown";
import { RealtimeStatusBadge } from "@/components/realtime-status-badge";
import { Search } from "@/components/search";
import { ThemeSwitch } from "@/components/theme-switch";
import { TimeRangePicker } from "@/components/time-range-picker";
import { Badge } from "@/components/ui/badge";
import { Tabs, TabsContent, TabsList, TabsTrigger } from "@/components/ui/tabs";
import {
  fetchCostMonitoring,
  fetchErrorsMonitoring,
  fetchPerformanceMonitoring,
  fetchRoutingMonitoring,
  fetchRuntimeMonitoring,
  fetchScriptsMonitoring,
  fetchTrafficMonitoring,
  type MonitoringQueryParams,
} from "./api";
import { CostView } from "./components/views/cost-view";
import { ErrorsView } from "./components/views/errors-view";
import { PerformanceView } from "./components/views/performance-view";
import { RoutingView } from "./components/views/routing-view";
import { RuntimeView } from "./components/views/runtime-view";
import { ScriptsView } from "./components/views/scripts-view";
import { UsageView } from "./components/views/usage-view";
import type {
  CostMonitoringResponse,
  ErrorsMonitoringResponse,
  MonitoringDimension,
  PerformanceMonitoringResponse,
  RoutingMonitoringResponse,
  RuntimeMonitoringDelta,
  RuntimeMonitoringResponse,
  ScriptsMonitoringResponse,
  TimeRangeKey,
  TrafficMonitoringResponse,
} from "./types";

const DIMENSIONS: MonitoringDimension[] = [
  "usage",
  "performance",
  "routing",
  "errors",
  "cost",
  "scripts",
  "runtime",
];

function parseDimension(raw: string | null): MonitoringDimension {
  if (
    raw === "usage" ||
    raw === "performance" ||
    raw === "routing" ||
    raw === "errors" ||
    raw === "cost" ||
    raw === "scripts" ||
    raw === "runtime"
  ) {
    return raw;
  }
  return "usage";
}

function parseRangeKey(raw: string | null, fallback: TimeRangeKey): TimeRangeKey {
  if (
    raw === "1h" ||
    raw === "6h" ||
    raw === "24h" ||
    raw === "7d" ||
    raw === "30d" ||
    raw === "90d"
  ) {
    return raw;
  }
  return fallback;
}

const MonitoringHeader = memo(function MonitoringHeader() {
  return (
    <Header fixed>
      <Search className="me-auto min-w-0" />
      <div className="flex items-center gap-2">
        <RealtimeStatusBadge />
        <GithubLink />
        <LanguageSwitch />
        <ThemeSwitch />
        <ProfileDropdown />
      </div>
    </Header>
  );
});

export function DataMonitoringPage() {
  const { t } = useTranslation();
  const { preferences } = usePreferences();
  const [searchParams, setSearchParams] = useSearchParams();

  const dimension = parseDimension(searchParams.get("tab"));
  const rawFrom = searchParams.get("from") ?? "";
  const rawTo = searchParams.get("to") ?? "";
  const dateFrom = parseLocalDate(rawFrom) ? rawFrom : "";
  const dateTo = parseLocalDate(rawTo) && (!dateFrom || rawTo >= dateFrom) ? rawTo : "";
  const hasCustomRange = Boolean(dateFrom || dateTo);
  const presetRange = parseRangeKey(searchParams.get("range"), preferences.defaultMonitoringRange);

  const [usageData, setUsageData] = useState<{ key: string; data: TrafficMonitoringResponse } | null>(null);
  const [perfData, setPerfData] = useState<{ key: string; data: PerformanceMonitoringResponse } | null>(null);
  const [routingData, setRoutingData] = useState<{ key: string; data: RoutingMonitoringResponse } | null>(null);
  const [errorsData, setErrorsData] = useState<{ key: string; data: ErrorsMonitoringResponse } | null>(null);
  const [costData, setCostData] = useState<{ key: string; data: CostMonitoringResponse } | null>(null);
  const [scriptsData, setScriptsData] = useState<{ key: string; data: ScriptsMonitoringResponse } | null>(null);
  const [runtimeData, setRuntimeData] = useState<{ key: string; data: RuntimeMonitoringResponse } | null>(null);

  const effectivePollMs =
    preferences.pollingIntervalMs > 0 ? preferences.pollingIntervalMs : 5000;

  const queryParams = useMemo<MonitoringQueryParams>(() => {
    if (hasCustomRange) {
      const effFrom = dateFrom || dateTo;
      const effTo = dateTo || dateFrom;
      const bounds = dateRangeBounds(effFrom, effTo);
      return {
        range: presetRange,
        startTime: bounds.startTime,
        endTime: bounds.endTime,
      };
    }
    return { range: presetRange };
  }, [dateFrom, dateTo, hasCustomRange, presetRange]);

  const queryKey = useMemo(() => JSON.stringify(queryParams), [queryParams]);

  const isLiveRange = useMemo(() => {
    if (!hasCustomRange) return true;
    const effTo = dateTo || dateFrom;
    return isDateRangeLive(effTo);
  }, [dateFrom, dateTo, hasCustomRange]);

  const autoRefresh =
    isLiveRange && (preferences.transportMode === "ws" || preferences.pollingIntervalMs > 0);

  const activeTopic = useMemo(() => {
    if (dimension === "usage") return "monitoring.traffic";
    if (dimension === "performance") return "monitoring.performance";
    if (dimension === "routing") return "monitoring.routing";
    if (dimension === "errors") return "monitoring.errors";
    if (dimension === "cost") return "monitoring.cost";
    if (dimension === "scripts") return "monitoring.scripts";
    return "monitoring.runtime";
  }, [dimension]);

  const wsParams = useMemo(
    () => ({
      range: queryParams.range,
      granularity: "auto",
      ...(queryParams.startTime ? { startTime: queryParams.startTime } : {}),
      ...(queryParams.endTime ? { endTime: queryParams.endTime } : {}),
    }),
    [queryParams],
  );

  const { isRefreshing, errorMsg } = useRealtimeSubscription<unknown>({
    topic: activeTopic,
    params: wsParams,
    pollIntervalMs: effectivePollMs,
    autoRefresh,
    trackLastUpdated: false,
    onData: (payload, mode) => {
      if (dimension === "usage") {
        setUsageData({ key: queryKey, data: payload as TrafficMonitoringResponse });
      } else if (dimension === "performance") {
        setPerfData({ key: queryKey, data: payload as PerformanceMonitoringResponse });
      } else if (dimension === "routing") {
        setRoutingData({ key: queryKey, data: payload as RoutingMonitoringResponse });
      } else if (dimension === "errors") {
        setErrorsData({ key: queryKey, data: payload as ErrorsMonitoringResponse });
      } else if (dimension === "cost") {
        setCostData({ key: queryKey, data: payload as CostMonitoringResponse });
      } else if (dimension === "scripts") {
        setScriptsData({ key: queryKey, data: payload as ScriptsMonitoringResponse });
      } else if (mode === "delta") {
        const delta = payload as RuntimeMonitoringDelta;
        const maxSamples =
          delta.window === "5m"
            ? 60
            : delta.window === "15m"
              ? 180
              : delta.window === "1h"
                ? 720
                : delta.window === "6h"
                  ? 360
                  : 1440;
        setRuntimeData((prev) => {
          if (!prev || prev.key !== queryKey || prev.data.window !== delta.window) {
            return {
              key: queryKey,
              data: {
                window: delta.window,
                intervalSecs: delta.intervalSecs,
                retainedSince: delta.retainedSince,
                clamped: delta.clamped,
                snapshot: delta.snapshot,
                channels: delta.channels,
                samples: delta.sample ? [delta.sample] : [],
              },
            };
          }
          const nextSamples = delta.sample
            ? [...prev.data.samples, delta.sample].slice(-maxSamples)
            : prev.data.samples;
          return {
            key: queryKey,
            data: {
              window: delta.window,
              intervalSecs: delta.intervalSecs,
              retainedSince: delta.retainedSince ?? prev.data.retainedSince,
              clamped: delta.clamped ?? prev.data.clamped,
              snapshot: delta.snapshot,
              channels: delta.channels,
              samples: nextSamples,
            },
          };
        });
      } else {
        setRuntimeData({ key: queryKey, data: payload as RuntimeMonitoringResponse });
      }
    },
    httpFetcher: (signal) => {
      if (dimension === "usage") return fetchTrafficMonitoring(queryParams, signal);
      if (dimension === "performance") return fetchPerformanceMonitoring(queryParams, signal);
      if (dimension === "routing") return fetchRoutingMonitoring(queryParams, signal);
      if (dimension === "errors") return fetchErrorsMonitoring(queryParams, signal);
      if (dimension === "cost") return fetchCostMonitoring(queryParams, signal);
      if (dimension === "scripts") return fetchScriptsMonitoring(queryParams, signal);
      return fetchRuntimeMonitoring(queryParams, signal);
    },
  });

  const updateParams = useCallback(
    (mutator: (next: URLSearchParams) => void) => {
      setSearchParams(
        (prev) => {
          const next = new URLSearchParams(prev);
          mutator(next);
          return next;
        },
        { replace: true },
      );
    },
    [setSearchParams],
  );

  const curUsage = usageData?.key === queryKey ? usageData.data : null;
  const curPerf = perfData?.key === queryKey ? perfData.data : null;
  const curRouting = routingData?.key === queryKey ? routingData.data : null;
  const curErrors = errorsData?.key === queryKey ? errorsData.data : null;
  const curCost = costData?.key === queryKey ? costData.data : null;
  const curScripts = scriptsData?.key === queryKey ? scriptsData.data : null;
  const curRuntime = runtimeData?.key === queryKey ? runtimeData.data : null;

  useErrorToast(t("monitoring.loadFailed"), errorMsg);

  return (
    <>
      <MonitoringHeader />

      <Main className="flex min-w-0 flex-1 flex-col gap-5">
        <div className="flex flex-wrap items-end justify-between gap-3">
          <div className="min-w-0 space-y-1">
            <h1 className="text-2xl font-bold tracking-tight">{t("monitoring.title")}</h1>
            <div className="flex flex-wrap items-center gap-2 text-sm text-muted-foreground">
              <span>{t("monitoring.subtitle")}</span>
              {dimension === "runtime" && curRuntime?.clamped ? (
                <Badge variant="outline" className="text-[11px] font-normal text-amber-600 dark:text-amber-400">
                  {t("monitoring.runtimeClampedHint")}
                </Badge>
              ) : null}
            </div>
          </div>

          <TimeRangePicker
            mode={hasCustomRange ? "custom" : "preset"}
            preset={presetRange}
            from={dateFrom}
            to={dateTo}
            onPresetChange={(nextRange) => {
              updateParams((next) => {
                next.delete("from");
                next.delete("to");
                if (nextRange !== preferences.defaultMonitoringRange) {
                  next.set("range", nextRange);
                } else {
                  next.delete("range");
                }
              });
            }}
            onCustomChange={(nextFrom, nextTo) => {
              updateParams((next) => {
                next.delete("range");
                if (nextFrom) next.set("from", nextFrom);
                else next.delete("from");
                if (nextTo) next.set("to", nextTo);
                else next.delete("to");
              });
            }}
            onResetCustom={() => {
              updateParams((next) => {
                next.delete("from");
                next.delete("to");
              });
            }}
          />
        </div>

        <Tabs
          value={dimension}
          onValueChange={(v) => {
            updateParams((next) => {
              next.set("tab", v);
            });
          }}
          className="space-y-5"
        >
          <div className="w-full overflow-x-auto pb-1">
            <TabsList className="grid w-full min-w-[440px] grid-cols-7">
              {DIMENSIONS.map((d) => (
                <TabsTrigger key={d} value={d}>
                  {t(`nav.items.${d}`)}
                </TabsTrigger>
              ))}
            </TabsList>
          </div>

          <TabsContent value="usage" className="mt-0">
            <UsageView data={curUsage} loading={isRefreshing && !curUsage} />
          </TabsContent>
          <TabsContent value="performance" className="mt-0">
            <PerformanceView data={curPerf} loading={isRefreshing && !curPerf} />
          </TabsContent>
          <TabsContent value="routing" className="mt-0">
            <RoutingView data={curRouting} loading={isRefreshing && !curRouting} />
          </TabsContent>
          <TabsContent value="errors" className="mt-0">
            <ErrorsView data={curErrors} loading={isRefreshing && !curErrors} />
          </TabsContent>
          <TabsContent value="cost" className="mt-0">
            <CostView data={curCost} loading={isRefreshing && !curCost} />
          </TabsContent>
          <TabsContent value="scripts" className="mt-0">
            <ScriptsView data={curScripts} loading={isRefreshing && !curScripts} />
          </TabsContent>
          <TabsContent value="runtime" className="mt-0">
            <RuntimeView data={curRuntime} loading={isRefreshing && !curRuntime} />
          </TabsContent>
        </Tabs>
      </Main>
    </>
  );
}
