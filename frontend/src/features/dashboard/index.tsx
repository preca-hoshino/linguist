import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { usePreferences } from "@/context/preferences-provider";
import { useErrorToast } from "@/hooks/use-error-toast";
import { useRealtimeSubscription } from "@/hooks/use-realtime-subscription";
import type { ModelType } from "@/features/catalog/types";
import { getBillingDashboard, billingError, type BillingDashboard } from "@/features/logs/api";
import { GithubLink } from "@/components/github-link";
import { RealtimeStatusBadge } from "@/components/realtime-status-badge";
import { LanguageSwitch } from "@/components/language-switch";
import { Header } from "@/components/layout/header";
import { Main } from "@/components/layout/main";
import { ProfileDropdown } from "@/components/profile-dropdown";
import { QuickConnectButton } from "@/components/quick-connect/quick-connect-button";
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

const OVERVIEW_DAILY_DAYS = 30;

export function DashboardPage() {
  const { t } = useTranslation();
  const { preferences } = usePreferences();

  const [leaderboardModelType, setLeaderboardModelType] = useState<ModelType | "">("");
  const [leaderboardSort, setLeaderboardSort] = useState<LeaderboardSort>("p50_decode_tps");
  const leaderboardDays = 30;
  const leaderboardTypeParam = leaderboardModelType || undefined;

  const handleLeaderboardModelTypeChange = (nextType: ModelType | "") => {
    setLeaderboardModelType(nextType);
    const nextNonChat = nextType !== "" && nextType !== "chat";
    const wasNonChat = leaderboardModelType !== "" && leaderboardModelType !== "chat";
    if (nextNonChat && !wasNonChat && leaderboardSort !== "success_rate" && leaderboardSort !== "http_success_rate") {
      setLeaderboardSort("avg_total_duration_ms");
    } else if (!nextNonChat && wasNonChat && leaderboardSort === "avg_total_duration_ms") {
      setLeaderboardSort("p50_decode_tps");
    }
  };

  const [overview, setOverview] = useState<OverviewResponse | null>(null);
  const [leaderboard, setLeaderboard] = useState<LeaderboardItem[] | null>(null);
  const [dailyModels, setDailyModels] = useState<DailyModelDay[] | null>(null);
  const [billing, setBilling] = useState<BillingDashboard | null>(null);
  const [billingErrorMessage, setBillingErrorMessage] = useState("");
  const [mcpLoading, setMcpLoading] = useState(true);
  const [dailyMcp, setDailyMcp] = useState<DailyMcpDay[]>([]);

  const effectivePollMs =
    preferences.pollingIntervalMs > 0 ? preferences.pollingIntervalMs : 5000;

  useEffect(() => {
    const controller = new AbortController();
    const load = () => {
      void fetchDailyMcp(OVERVIEW_DAILY_DAYS, controller.signal)
        .then((rows) => {
          if (!controller.signal.aborted) {
            setDailyMcp(rows);
            setMcpLoading(false);
          }
        })
        .catch(() => {
          if (!controller.signal.aborted) {
            setMcpLoading(false);
          }
        });
    };
    load();
    const timer = window.setInterval(load, effectivePollMs);
    return () => {
      controller.abort();
      window.clearInterval(timer);
    };
  }, [effectivePollMs]);

  const overviewSub = useRealtimeSubscription<OverviewResponse>({
    topic: "stats.overview",
    params: {
      projectId: "",
      providerId: "",
      days: 365,
    },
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
      ...(leaderboardTypeParam ? { modelType: leaderboardTypeParam } : {}),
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
        leaderboardTypeParam,
      ),
  });

  const dailySub = useRealtimeSubscription<DailyModelDay[]>({
    topic: "stats.dailyModels",
    params: {
      projectId: "",
      providerId: "",
      days: OVERVIEW_DAILY_DAYS,
    },
    pollIntervalMs: effectivePollMs,
    autoRefresh: true,
    onData: (data) => {
      setDailyModels(data);
    },
    httpFetcher: (signal) =>
      fetchDailyModels("", "", OVERVIEW_DAILY_DAYS, signal),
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

  useErrorToast(t("dashboard.loadFailed"), errorMsg);

  return (
    <>
      <Header fixed>
        <Search className="me-auto" />
        <div className="flex items-center gap-2">
          <RealtimeStatusBadge />
          <QuickConnectButton />
          <GithubLink />
          <LanguageSwitch />
          <ThemeSwitch />
          <ProfileDropdown />
        </div>
      </Header>

      <Main className="flex min-w-0 flex-1 flex-col gap-4 sm:gap-6">
        <div className="flex flex-wrap items-end justify-between gap-3">
          <div className="min-w-0 space-y-1">
            <h1 className="text-2xl font-bold tracking-tight">
              {t("dashboard.title")}
            </h1>
            <p className="text-sm text-muted-foreground">
              {t("dashboard.subtitle")}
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
          modelType={leaderboardModelType}
          loading={!leaderboard && leaderboardSub.isRefreshing}
          onSortChange={setLeaderboardSort}
          onModelTypeChange={handleLeaderboardModelTypeChange}
        />

        <TokenStackedChart
          daysData={dailyModels ?? []}
          daysWindow={OVERVIEW_DAILY_DAYS}
          loading={!dailyModels && dailySub.isRefreshing}
        />

        <McpDailyCallsChart
          daysData={dailyMcp}
          daysWindow={OVERVIEW_DAILY_DAYS}
          loading={mcpLoading && dailyMcp.length === 0}
        />
      </Main>
    </>
  );
}
