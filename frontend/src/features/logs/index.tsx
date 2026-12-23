import { memo, useCallback, useMemo, useState } from "react";
import { useSearchParams } from "react-router";
import { useTranslation } from "react-i18next";
import { usePreferences } from "@/context/preferences-provider";
import { useErrorToast } from "@/hooks/use-error-toast";
import { useRealtime } from "@/context/realtime-provider";
import { useRealtimeSubscription } from "@/hooks/use-realtime-subscription";
import { isModelType } from "@/features/catalog/model-types";
import type { ModelType } from "@/features/catalog/types";
import { fetchRecentRequests } from "@/features/dashboard/api";
import type { FilterEntityItem, RecentRequestItem, RecentRequestsResponse } from "@/features/dashboard/types";
import { GithubLink } from "@/components/github-link";
import { LanguageSwitch } from "@/components/language-switch";
import { Header } from "@/components/layout/header";
import { Main } from "@/components/layout/main";
import { ProfileDropdown } from "@/components/profile-dropdown";
import { QuickConnectButton } from "@/components/quick-connect/quick-connect-button";
import { RealtimeStatusBadge } from "@/components/realtime-status-badge";
import { Search } from "@/components/search";
import { ThemeSwitch } from "@/components/theme-switch";
import { RequestBillingSheet } from "./components/request-billing-sheet";
import { RequestsTable } from "./components/requests-table";
import { isActivePhase, isTerminal, parseRequestPhase, type LiveRequest } from "./lifecycle";
import { dateRangeBounds, isWithinDateRange, parseLocalDate } from "./date-range";
import { reconcileRecentRequests } from "./history";
import { useLiveRequests } from "./use-live-requests";

const EMPTY_HISTORY: RecentRequestItem[] = [];
const EMPTY_ENTITIES: FilterEntityItem[] = [];
const EMPTY_LIVE: LiveRequest[] = [];

const LogsHeader = memo(function LogsHeader() {
  return (
    <Header fixed>
      <Search className="me-auto min-w-0" />
      <div className="flex items-center gap-2">
        <QuickConnectButton />
        <RealtimeStatusBadge />
        <GithubLink />
        <LanguageSwitch />
        <ThemeSwitch />
        <ProfileDropdown />
      </div>
    </Header>
  );
});

export function RequestLogsPage() {
  const { t } = useTranslation();
  const { preferences } = usePreferences();
  const { isLiveWs } = useRealtime();
  const [searchParams, setSearchParams] = useSearchParams();

  const selectedProject = searchParams.get("project") ?? "";
  const selectedProvider = searchParams.get("provider") ?? "";
  const selectedModel = searchParams.get("model") ?? "";
  const rawModelType = searchParams.get("model_type") ?? "";
  const selectedModelType: ModelType | "" = isModelType(rawModelType) ? rawModelType : "";
  const selectedStatus = parseRequestPhase(searchParams.get("status"));
  const liveOnly = isActivePhase(selectedStatus);
  const rawFrom = searchParams.get("from") ?? "";
  const rawTo = searchParams.get("to") ?? "";
  const dateFrom = parseLocalDate(rawFrom) ? rawFrom : "";
  const dateTo = parseLocalDate(rawTo) && (!dateFrom || rawTo >= dateFrom) ? rawTo : "";
  const start = searchParams.get("start") ?? "";
  const end = searchParams.get("end") ?? "";
  const dateBounds = useMemo(() => Date.parse(start) < Date.parse(end)
    ? { startTime: new Date(start).toISOString(), endTime: new Date(end).toISOString() }
    : dateRangeBounds(dateFrom, dateTo), [start, end, dateFrom, dateTo]);
  const page = Math.max(1, Number(searchParams.get("page") ?? "1") || 1);
  const rawPageSize = Number(searchParams.get("page_size") ?? "");
  const pageSize =
    rawPageSize === 20 || rawPageSize === 50 || rawPageSize === 100
      ? rawPageSize
      : preferences.defaultLogsPageSize;

  const historyParams = {
    projectId: selectedProject,
    providerId: selectedProvider,
    modelId: selectedModel,
    ...(selectedModelType ? { modelType: selectedModelType } : {}),
    status: selectedStatus === "completed" ? "success" : selectedStatus === "failed" ? "error" : undefined,
    ...dateBounds,
    page: liveOnly ? 1 : page,
    pageSize,
  };
  const historyKey = JSON.stringify(historyParams);
  const autoRefresh = preferences.transportMode === "ws" || preferences.pollingIntervalMs > 0;
  const [history, setHistory] = useState<{ key: string; data: RecentRequestsResponse } | null>(null);
  const [selectedRequestUid, setSelectedRequestUid] = useState<string | null>(null);
  const { items: lifecycleRows, finishedRoots } = useLiveRequests(isLiveWs);
  const effectivePollMs = preferences.pollingIntervalMs || 5000;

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

  const { isRefreshing, errorMsg } =
    useRealtimeSubscription<RecentRequestsResponse>({
      topic: "stats.recentRequests",
      params: historyParams,
      pollIntervalMs: effectivePollMs,
      autoRefresh,
      trackLastUpdated: false,
      onData: (resp) => {
        setHistory((previous) => {
          const next = reconcileRecentRequests(previous?.data, resp);
          return previous?.key === historyKey && previous.data === next ? previous : { key: historyKey, data: next };
        });
        if (!liveOnly && resp.totalPages > 0 && page > resp.totalPages) {
          updateParams((next) => {
            if (resp.totalPages > 1) {
              next.set("page", String(resp.totalPages));
            } else {
              next.delete("page");
            }
          });
        }
      },
      httpFetcher: (signal) => fetchRecentRequests(historyParams, signal),
    });

  const data = history?.key === historyKey ? history.data : undefined;
  const catalog = history?.data;
  const historyItems = liveOnly ? EMPTY_HISTORY : data?.items ?? EMPTY_HISTORY;
  const persistedUids = useMemo(() => new Set(historyItems.map((item) => item.requestUid)), [historyItems]);
  const liveRetryRoots = useMemo(() => new Set(lifecycleRows.filter((item) => item.attemptIndex > 1).map((item) => item.requestUid)), [lifecycleRows]);
  const liveItems = useMemo(() => {
    if ((!liveOnly && page !== 1) || lifecycleRows.length === 0) return EMPTY_LIVE;
    return lifecycleRows.filter((item) => {
      if (selectedStatus && item.phase !== selectedStatus) return false;
      if (isTerminal(item.phase) && persistedUids.has(item.attemptUid ?? item.requestUid)) return false;
      return isWithinDateRange(item.createdAt, dateBounds)
        && (!selectedProject || item.projectId === selectedProject)
        && (!selectedProvider || item.providerId === selectedProvider)
        && (!selectedModel || item.modelId === selectedModel)
        && (!selectedModelType || (item.modelType ?? "chat") === selectedModelType);
    }).sort((a, b) => b.createdAt.localeCompare(a.createdAt));
  }, [dateBounds, lifecycleRows, liveOnly, page, persistedUids, selectedModel, selectedModelType, selectedProject, selectedProvider, selectedStatus]);
  const items = useMemo(() => {
    if (liveItems.length === 0) return historyItems;
    // Logs can be persisted before the completion event reaches the browser.
    const liveAttempts = new Set(liveItems.map((item) => item.attemptUid ?? item.requestUid));
    const visible = historyItems.filter((item) => !liveAttempts.has(item.requestUid));
    return visible.length === historyItems.length ? historyItems : visible;
  }, [historyItems, liveItems]);

  useErrorToast(t("logs.loadFailed"), errorMsg);

  return (
    <>
      <LogsHeader />

      <Main className="flex min-w-0 flex-1 flex-col gap-4 sm:gap-6">
        <div>
          <h1 className="text-2xl font-bold tracking-tight">{t("logs.title")}</h1>
          <p className="text-sm text-muted-foreground">{t("logs.subtitle")}</p>
        </div>

        {Date.parse(start) < Date.parse(end) && (
          <div className="flex flex-wrap gap-2 text-sm text-muted-foreground">
            {new Date(start).toLocaleString()} – {new Date(end).toLocaleString()}
            <button className="underline" onClick={() => { updateParams(next => { next.delete("start"); next.delete("end"); next.delete("page"); }); }}>{t("logsExtras.clearRange")}</button>
          </div>
        )}

        <RequestsTable
          items={items}
          liveRetryRoots={liveRetryRoots}
          liveItems={liveItems}
          finishedRoots={finishedRoots}
          isLiveWs={isLiveWs}
          projects={catalog?.projects ?? EMPTY_ENTITIES}
          providers={catalog?.providers ?? EMPTY_ENTITIES}
          models={catalog?.models ?? EMPTY_ENTITIES}
          selectedProject={selectedProject}
          selectedProvider={selectedProvider}
          selectedModel={selectedModel}
          selectedModelType={selectedModelType}
          selectedStatus={selectedStatus}
          dateFrom={dateFrom}
          dateTo={dateTo}
          page={data?.page ?? page}
          pageSize={data?.pageSize ?? pageSize}
          total={data?.total ?? 0}
          totalPages={data?.totalPages ?? 1}
          isLoading={!liveOnly && !data && liveItems.length === 0 && isRefreshing}
          isFetching={!liveOnly && !data && isRefreshing}
          onProjectChange={(val) => {
            updateParams((next) => {
              if (val) next.set("project", val);
              else next.delete("project");
              next.delete("page");
            });
          }}
          onProviderChange={(val) => {
            updateParams((next) => {
              if (val) next.set("provider", val);
              else next.delete("provider");
              next.delete("page");
            });
          }}
          onModelChange={(val) => {
            updateParams((next) => {
              if (val) next.set("model", val);
              else next.delete("model");
              next.delete("page");
            });
          }}
          onModelTypeChange={(val) => {
            updateParams((next) => {
              if (val) next.set("model_type", val);
              else next.delete("model_type");
              next.delete("page");
            });
          }}
          onStatusChange={(val) => {
            updateParams((next) => {
              if (val) next.set("status", val);
              else next.delete("status");
              next.delete("page");
            });
          }}
          onDateRangeChange={(from, to) => {
            updateParams((next) => {
              next.delete("start"); next.delete("end");
              if (from) next.set("from", from);
              else next.delete("from");
              if (to) next.set("to", to);
              else next.delete("to");
              next.delete("page");
            });
          }}
          onResetFilters={() => {
            updateParams((next) => {
              next.delete("project");
              next.delete("provider");
              next.delete("model");
              next.delete("model_type");
              next.delete("status");
              next.delete("start"); next.delete("end");
              next.delete("from");
              next.delete("to");
              next.delete("page");
            });
          }}
          onPageChange={(nextPage) => {
            updateParams((next) => {
              if (nextPage > 1) next.set("page", String(nextPage));
              else next.delete("page");
            });
          }}
          onPageSizeChange={(nextSize) => {
            updateParams((next) => {
              if (nextSize !== preferences.defaultLogsPageSize) {
                next.set("page_size", String(nextSize));
              } else {
                next.delete("page_size");
              }
              next.delete("page");
            });
          }}
          onSelectBilling={setSelectedRequestUid}
        />
      </Main>

      <RequestBillingSheet
        requestUid={selectedRequestUid}
        probe={items.find(item => item.requestUid === selectedRequestUid)?.probe}
        onClose={() => {
          setSelectedRequestUid(null);
        }}
      />
    </>
  );
}
