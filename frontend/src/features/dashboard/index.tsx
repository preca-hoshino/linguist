import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { usePreferences } from "@/context/preferences-provider";
import { useErrorToast } from "@/hooks/use-error-toast";
import { useRealtimeSubscription } from "@/hooks/use-realtime-subscription";
import { getBillingDashboard, billingError, type BillingDashboard } from "@/features/logs/api";
import { GithubLink } from "@/components/github-link";
import { RealtimeStatusBadge } from "@/components/realtime-status-badge";
import { LanguageSwitch } from "@/components/language-switch";
import { Header } from "@/components/layout/header";
import { Main } from "@/components/layout/main";
import { ProfileDropdown } from "@/components/profile-dropdown";
import { Search } from "@/components/search";
import { ThemeSwitch } from "@/components/theme-switch";
import {
  fetchDailyMcp,
  fetchDailyModels,
  fetchLeaderboard,
  fetchOverview,
  type DailyMcpDay,
} from "./api";
import { ContributionWall } from "./components/contribution-wall";
import { McpDailyCallsChart } from "./components/dual-overview-panels";
import { DashboardKpiCards } from "./components/kpi-cards";
import { ModelLeaderboard } from "./components/model-leaderboard";
import { TokenStackedChart } from "./components/token-stacked-chart";
import type {
  DailyModelDay,
  LeaderboardItem,
  LeaderboardSort,
  OverviewResponse,
} from "./types";

export function DashboardPage() {
  const { t } = useTranslation();
  const { preferences } = usePreferences();

  const [leaderboardSort, setLeaderboardSort] = useState<LeaderboardSort>("p50_decode_tps");
  const leaderboardDays = 30;
  const [dailyDays, setDailyDays] = useState(30);
  const [mcpDailyDays, setMcpDailyDays] = useState(30);

  const [overview, setOverview] = useState<OverviewResponse | null>(null);
  const [leaderboard, setLeaderboard] = useState<LeaderboardItem[] | null>(null);
  const [dailyModels, setDailyModels] = useState<DailyModelDay[] | null>(null);
  const [billing, setBilling] = useState<BillingDashboard | null>(null);
  const [billingErrorMessage, setBillingErrorMessage] = useState("");
  const [mcpLoading, setMcpLoading] = useState(true);
  const [dailyMcp, setDailyMcp] = useState<DailyMcpDay[]>([]);

  useEffect(() => {
    const controller = new AbortController();
    setMcpLoading(true);
    void fetchDailyMcp(mcpDailyDays, controller.signal)
      .then(setDailyMcp)
      .catch(() => {})
      .finally(() => {
        if (!controller.signal.aborted) setMcpLoading(false);
      });
    return () => { controller.abort(); };
  }, [overview, mcpDailyDays]);

  const effectivePollMs =
    preferences.pollingIntervalMs > 0 ? preferences.pollingIntervalMs : 5000;

  const overviewSub = useRealtimeSubscription<OverviewResponse>({
    topic: "stats.overview",
    params: { projectId: "", providerId: "", days: 365 },
    pollIntervalMs: effectivePollMs,
    autoRefresh: true,
    onData: (data) => {
      setOverview(data);
    },
    httpFetcher: (signal) => fetchOverview("", "", 365, signal),
  });

  const leaderboardSub = useRealtimeSubscription<LeaderboardItem[]>({
    topic: "stats.leaderboard",
    params: {
      projectId: "",
      providerId: "",
      days: leaderboardDays,
      sort: leaderboardSort,
    },
    pollIntervalMs: effectivePollMs,
    autoRefresh: true,
    onData: (data) => {
      setLeaderboard(data);
    },
    httpFetcher: (signal) =>
      fetchLeaderboard(
        "",
        "",
        leaderboardDays,
        leaderboardSort,
        signal,
      ),
  });

  const dailySub = useRealtimeSubscription<DailyModelDay[]>({
    topic: "stats.dailyModels",
    params: { projectId: "", providerId: "", days: dailyDays },
    pollIntervalMs: effectivePollMs,
    autoRefresh: true,
    onData: (data) => {
      setDailyModels(data);
    },
    httpFetcher: (signal) => fetchDailyModels("", "", dailyDays, signal),
  });

  const billingSub = useRealtimeSubscription<BillingDashboard>({
    topic: "billing.dashboard",
    params: {
      projectId: null,
      providerId: null,
      ...(preferences.displayCurrency ? { displayCurrency: preferences.displayCurrency } : {}),
      requestUids: [],
    },
    pollIntervalMs: effectivePollMs,
    autoRefresh: true,
    onData: (data) => {
      setBilling(data);
      setBillingErrorMessage("");
    },
    onError: (err) => {
      setBilling(null);
      setBillingErrorMessage(billingError(err));
    },
    httpFetcher: (signal) =>
      getBillingDashboard("", "", [], signal, preferences.displayCurrency),
  });

  const errorMsg = overviewSub.errorMsg ?? leaderboardSub.errorMsg ?? dailySub.errorMsg;
  const lastUpdated =
    overviewSub.lastUpdated ?? leaderboardSub.lastUpdated ?? dailySub.lastUpdated;

  useErrorToast(t("dashboard.loadFailed"), errorMsg);

  return (
    <>
      <Header fixed>
        <Search className="me-auto" />
        <div className="flex items-center gap-2">
          <RealtimeStatusBadge />
          <GithubLink />
          <LanguageSwitch />
          <ThemeSwitch />
          <ProfileDropdown />
        </div>
      </Header>

      <Main className="flex flex-1 flex-col gap-5">
        <div className="flex flex-wrap items-end justify-between gap-3">
          <div>
            <h1 className="text-2xl font-bold tracking-tight">
              {overview?.title ?? t("dashboard.title")}
            </h1>
            <p className="text-sm text-muted-foreground">
              {t("dashboard.subtitle")}
              {lastUpdated ? ` · ${t("dashboard.updatedAt", { time: lastUpdated })}` : ""}
            </p>
          </div>
        </div>

        <DashboardKpiCards
          summary={overview?.summary ?? null}
          loading={overviewSub.isRefreshing}
          billing={billing}
          billingError={billingErrorMessage}
          billingLoading={billingSub.isRefreshing && !billing && !billingErrorMessage}
        />

        <ContributionWall
          days={overview?.days ?? []}
          billing={billing}
          loading={!overview && overviewSub.isRefreshing}
        />

        <ModelLeaderboard
          items={leaderboard ?? []}
          sort={leaderboardSort}
          loading={!leaderboard && leaderboardSub.isRefreshing}
          onSortChange={setLeaderboardSort}
        />

        <TokenStackedChart
          daysData={dailyModels ?? []}
          daysWindow={dailyDays}
          loading={!dailyModels && dailySub.isRefreshing}
          onDaysWindowChange={setDailyDays}
        />

        <McpDailyCallsChart
          daysData={dailyMcp}
          daysWindow={mcpDailyDays}
          loading={mcpLoading && dailyMcp.length === 0}
          onDaysWindowChange={setMcpDailyDays}
        />
      </Main>
    </>
  );
}
