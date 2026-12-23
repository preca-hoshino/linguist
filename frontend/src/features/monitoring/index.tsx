import { memo, useCallback, useEffect, useMemo, useState } from "react";
import { useSearchParams } from "react-router";
import { useTranslation } from "react-i18next";
import { usePreferences } from "@/context/preferences-provider";
import { useErrorToast } from "@/hooks/use-error-toast";
import { useRealtimeSubscription } from "@/hooks/use-realtime-subscription";
import { dateRangeBounds, isDateRangeLive, parseLocalDate } from "@/lib/date-range";
import { cn } from "@/lib/utils";
import { GithubLink } from "@/components/github-link";
import { LanguageSwitch } from "@/components/language-switch";
import { Header } from "@/components/layout/header";
import { Main } from "@/components/layout/main";
import { ProfileDropdown } from "@/components/profile-dropdown";
import { RealtimeStatusBadge } from "@/components/realtime-status-badge";
import { Search } from "@/components/search";
import { ThemeSwitch } from "@/components/theme-switch";
import { TimeRangePicker } from "@/components/time-range-picker";
import { Tabs, TabsContent, TabsList, TabsTrigger } from "@/components/ui/tabs";
import {
  fetchCostMonitoring,
  fetchErrorsMonitoring,
  fetchPerformanceMonitoring,
  fetchRoutingMonitoring,
  fetchRuntimeMonitoring,
  fetchScriptsMonitoring,
  fetchStorageMonitoring,
  fetchTrafficMonitoring,
  type MonitoringQueryParams,
} from "./api";
import { CostView } from "./components/views/cost-view";
import { FxView } from "./components/views/fx-view";
import { ErrorsView } from "./components/views/errors-view";
import {
  McpCostSessionsView,
  McpErrorsView,
  McpPerformanceForwardingView,
  McpUsageView,
} from "./components/views/mcp-views";
import { PerformanceView } from "./components/views/performance-view";
import { RoutingView } from "./components/views/routing-view";
import { RuntimeView } from "./components/views/runtime-view";
import { ScriptsView } from "./components/views/scripts-view";
import { StorageView } from "./components/views/storage-view";
import { UsageView } from "./components/views/usage-view";
import type {
  CostMonitoringResponse,
  ErrorsMonitoringResponse,
  MonitoringDimension,
  PerformanceMonitoringResponse,
  RoutingMonitoringResponse,
  RuntimeMonitoringResponse,
  ScriptsMonitoringResponse,
  StorageMonitoringResponse,
  TimeRangeKey,
  TrafficMonitoringResponse,
} from "./types";

type DataScope = "core" | "model" | "mcp";

const SCOPES: { key: DataScope; labelKey: string }[] = [
  { key: "core", labelKey: "monitoring.scopes.core" },
  { key: "model", labelKey: "monitoring.scopes.model" },
  { key: "mcp", labelKey: "monitoring.scopes.mcp" },
];

const CORE_TABS: { key: "scripts" | "runtime" | "storage" | "fx"; labelKey: string }[] = [
  { key: "scripts", labelKey: "monitoring.coreTabs.scripts" },
  { key: "runtime", labelKey: "monitoring.coreTabs.runtime" },
  { key: "storage", labelKey: "monitoring.coreTabs.storage" },
  { key: "fx", labelKey: "monitoring.coreTabs.fx" },
];

const MODEL_TABS: { key: "usage" | "performance" | "routing" | "errors" | "cost"; labelKey: string }[] = [
  { key: "usage", labelKey: "nav.items.usage" },
  { key: "performance", labelKey: "nav.items.performance" },
  { key: "routing", labelKey: "nav.items.routing" },
  { key: "errors", labelKey: "nav.items.errors" },
  { key: "cost", labelKey: "nav.items.cost" },
];

const MCP_TABS: { key: "usage" | "performance" | "errors" | "cost"; labelKey: string }[] = [
  { key: "usage", labelKey: "monitoring.mcpTabs.usage" },
  { key: "performance", labelKey: "monitoring.mcpTabs.performance" },
  { key: "errors", labelKey: "monitoring.mcpTabs.errors" },
  { key: "cost", labelKey: "monitoring.mcpTabs.cost" },
];

function parseScope(raw: string | null): DataScope {
  if (raw === "core" || raw === "model" || raw === "mcp") return raw;
  return "model";
}

function parseDimension(raw: string): MonitoringDimension {
  if (
    raw === "usage" ||
    raw === "performance" ||
    raw === "routing" ||
    raw === "errors" ||
    raw === "cost" ||
    raw === "scripts" ||
    raw === "runtime" ||
    raw === "fx" ||
    raw === "storage"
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

const MonitoringHeader = memo(function MonitoringHeader({
  scope,
  onScopeChange,
}: {
  scope: DataScope;
  onScopeChange: (next: DataScope) => void;
}) {
  const { t } = useTranslation();
  return (
    <Header fixed>
      <nav aria-label={t("monitoring.scopes.ariaLabel")} className="flex items-center gap-4 lg:gap-6">
        {SCOPES.map((item) => {
          const active = scope === item.key;
          return (
            <button
              key={item.key}
              type="button"
              aria-current={active ? "page" : undefined}
              onClick={() => { onScopeChange(item.key); }}
              className={cn(
                "cursor-pointer whitespace-nowrap text-sm font-medium transition-colors hover:text-primary",
                active ? "text-foreground" : "text-muted-foreground",
              )}
            >
              {t(item.labelKey as never)}
            </button>
          );
        })}
      </nav>
      <div className="ms-auto flex items-center gap-1 sm:gap-2">
        <Search className="hidden min-w-0 sm:flex" />
        <RealtimeStatusBadge />
        <span className="hidden sm:inline-flex"><GithubLink /></span>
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

  const scope = parseScope(searchParams.get("scope"));
  const activeTabs = scope === "core" ? CORE_TABS : scope === "model" ? MODEL_TABS : MCP_TABS;
  const rawTab = searchParams.get("tab");
  const activeTab = activeTabs.some((item) => item.key === rawTab)
    ? (rawTab as string)
    : (activeTabs[0]?.key ?? "usage");
  const dimension = parseDimension(activeTab);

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
  const [storageData, setStorageData] = useState<StorageMonitoringResponse | null>(null);
  const [storageLoading, setStorageLoading] = useState(false);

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
    enabled: scope !== "mcp" && activeTab !== "fx",
    pollIntervalMs: effectivePollMs,
    autoRefresh,
    trackLastUpdated: false,
    onData: (payload) => {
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

  useEffect(() => {
    if (scope !== "core" || activeTab !== "storage") return;
    let active = true;
    const loadStorage = (initial: boolean) => {
      if (initial) setStorageLoading(true);
      void fetchStorageMonitoring()
        .then((res) => {
          if (active) setStorageData(res);
        })
        .catch(() => {})
        .finally(() => {
          if (active && initial) setStorageLoading(false);
        });
    };
    loadStorage(true);
    const timer = autoRefresh ? window.setInterval(() => { loadStorage(false); }, effectivePollMs) : null;
    return () => {
      active = false;
      if (timer !== null) window.clearInterval(timer);
    };
  }, [scope, activeTab, autoRefresh, effectivePollMs]);

  useErrorToast(t("monitoring.loadFailed"), scope !== "mcp" && activeTab !== "fx" ? errorMsg : null);

  const tabsListClass =
    scope === "core"
      ? "grid w-full min-w-[320px] grid-cols-4"
      : scope === "model"
        ? "grid w-full min-w-[360px] grid-cols-5"
        : "grid w-full min-w-[320px] grid-cols-4";

  return (
    <>
      <MonitoringHeader
        scope={scope}
        onScopeChange={(nextScope) => {
          updateParams((next) => {
            next.set("scope", nextScope);
            next.delete("tab");
          });
        }}
      />

      <Main className="flex min-w-0 flex-1 flex-col gap-5">
        <div className="flex flex-wrap items-end justify-between gap-3">
          <div className="min-w-0 space-y-1">
            <h1 className="text-2xl font-bold tracking-tight">
              {scope === "core"
                ? t("monitoring.scopes.coreTitle")
                : scope === "model"
                  ? t("monitoring.scopes.modelTitle")
                  : t("monitoring.scopes.mcpTitle")}
            </h1>
            <p className="text-sm text-muted-foreground">
              {scope === "core"
                ? t("monitoring.scopes.coreSubtitle")
                : scope === "model"
                  ? t("monitoring.scopes.modelSubtitle")
                  : t("monitoring.scopes.mcpSubtitle")}
            </p>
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
          value={activeTab}
          onValueChange={(v) => {
            updateParams((next) => {
              next.set("tab", v);
            });
          }}
          className="space-y-5"
        >
          <div className="w-full overflow-x-auto pb-1">
            <TabsList className={tabsListClass}>
              {activeTabs.map((d) => (
                <TabsTrigger key={d.key} value={d.key}>
                  {t(d.labelKey as never)}
                </TabsTrigger>
              ))}
            </TabsList>
          </div>

          {scope === "core" ? (
            <>
              <TabsContent value="scripts" className="mt-0">
                <ScriptsView data={curScripts} loading={isRefreshing && !curScripts} />
              </TabsContent>
              <TabsContent value="runtime" className="mt-0">
                <RuntimeView data={curRuntime} loading={isRefreshing && !curRuntime} />
              </TabsContent>
              <TabsContent value="fx" className="mt-0">
                <FxView queryParams={queryParams} />
              </TabsContent>
              <TabsContent value="storage" className="mt-0">
                <StorageView
                  runtime={curRuntime}
                  storage={storageData}
                  loading={(isRefreshing && !curRuntime) || (storageLoading && !storageData)}
                />
              </TabsContent>
            </>
          ) : scope === "model" ? (
            <>
              <TabsContent value="usage" className="mt-0">
                <UsageView
                  data={curUsage}
                  loading={isRefreshing && !curUsage}
                  queryParams={queryParams}
                  autoRefresh={autoRefresh}
                  pollIntervalMs={effectivePollMs}
                />
              </TabsContent>
              <TabsContent value="performance" className="mt-0">
                <PerformanceView
                  data={curPerf}
                  loading={isRefreshing && !curPerf}
                  queryParams={queryParams}
                  autoRefresh={autoRefresh}
                  pollIntervalMs={effectivePollMs}
                />
              </TabsContent>
              <TabsContent value="routing" className="mt-0">
                <RoutingView data={curRouting} loading={isRefreshing && !curRouting} />
              </TabsContent>
              <TabsContent value="errors" className="mt-0">
                <ErrorsView
                  data={curErrors}
                  loading={isRefreshing && !curErrors}
                  queryParams={queryParams}
                  autoRefresh={autoRefresh}
                  pollIntervalMs={effectivePollMs}
                />
              </TabsContent>
              <TabsContent value="cost" className="mt-0">
                <CostView
                  data={curCost}
                  loading={isRefreshing && !curCost}
                  queryParams={queryParams}
                  autoRefresh={autoRefresh}
                  pollIntervalMs={effectivePollMs}
                />
              </TabsContent>
            </>
          ) : (
            <>
              <TabsContent value="usage" className="mt-0">
                <McpUsageView queryParams={queryParams} />
              </TabsContent>
              <TabsContent value="performance" className="mt-0">
                <McpPerformanceForwardingView queryParams={queryParams} />
              </TabsContent>
              <TabsContent value="errors" className="mt-0">
                <McpErrorsView queryParams={queryParams} />
              </TabsContent>
              <TabsContent value="cost" className="mt-0">
                <McpCostSessionsView queryParams={queryParams} />
              </TabsContent>
            </>
          )}
        </Tabs>
      </Main>
    </>
  );
}
