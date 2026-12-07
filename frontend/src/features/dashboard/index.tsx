import { useState } from "react";
import { usePreferences } from "@/context/preferences-provider";
import { useRealtimeSubscription } from "@/hooks/use-realtime-subscription";
import { getBillingDashboard, billingError, type BillingDashboard } from "@/features/logs/api";
import { ConfigDrawer } from "@/components/config-drawer";
import { GithubLink } from "@/components/github-link";
import { LanguageSwitch } from "@/components/language-switch";
import { Header } from "@/components/layout/header";
import { Main } from "@/components/layout/main";
import { ProfileDropdown } from "@/components/profile-dropdown";
import { Search } from "@/components/search";
import { ThemeSwitch } from "@/components/theme-switch";
import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { fetchDailyModels, fetchLeaderboard, fetchOverview } from "./api";
import { ContributionWall } from "./components/contribution-wall";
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
  const { preferences } = usePreferences();

  const [leaderboardDays, setLeaderboardDays] = useState(30);
  const [leaderboardSort, setLeaderboardSort] = useState<LeaderboardSort>("avg_decode_tps");
  const [dailyDays, setDailyDays] = useState(30);

  const [overview, setOverview] = useState<OverviewResponse | null>(null);
  const [leaderboard, setLeaderboard] = useState<LeaderboardItem[] | null>(null);
  const [dailyModels, setDailyModels] = useState<DailyModelDay[] | null>(null);
  const [billing, setBilling] = useState<BillingDashboard | null>(null);
  const [billingErrorMessage, setBillingErrorMessage] = useState("");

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
      ...(leaderboardDays > 0 ? { days: leaderboardDays } : {}),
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
        leaderboardDays > 0 ? leaderboardDays : undefined,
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

  return (
    <>
      <Header fixed>
        <Search className="me-auto" />
        <div className="flex items-center gap-2">
          <GithubLink />
          <LanguageSwitch />
          <ThemeSwitch />
          <ConfigDrawer />
          <ProfileDropdown />
        </div>
      </Header>

      <Main className="flex flex-1 flex-col gap-5">
        <div className="flex flex-wrap items-end justify-between gap-3">
          <div>
            <h1 className="text-2xl font-bold tracking-tight">
              {overview?.title ?? "统计总览"}
            </h1>
            <p className="text-sm text-muted-foreground">
              Programmable OpenAI Chat Gateway &amp; Token Telemetry
              {lastUpdated ? ` · 更新于 ${lastUpdated}` : ""}
            </p>
          </div>
        </div>

        {errorMsg ? (
          <Alert variant="destructive">
            <AlertTitle>数据加载失败</AlertTitle>
            <AlertDescription>{errorMsg}</AlertDescription>
          </Alert>
        ) : null}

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
          days={leaderboardDays}
          sort={leaderboardSort}
          loading={!leaderboard && leaderboardSub.isRefreshing}
          onDaysChange={setLeaderboardDays}
          onSortChange={setLeaderboardSort}
        />

        <TokenStackedChart
          daysData={dailyModels ?? []}
          daysWindow={dailyDays}
          loading={!dailyModels && dailySub.isRefreshing}
          onDaysWindowChange={setDailyDays}
        />
      </Main>
    </>
  );
}
