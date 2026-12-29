import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { usePreferences } from "@/context/preferences-provider";
import { useErrorToast } from "@/hooks/use-error-toast";
import type { ModelType } from "@/features/catalog/types";
import { billingError, type BillingDashboard } from "@/features/logs/api";
import { batchErrorMessage, streamBatchRead, type BatchRequestItem } from "@/lib/batch";
import { GithubLink } from "@/components/github-link";
import { RealtimeStatusBadge } from "@/components/realtime-status-badge";
import { LanguageSwitch } from "@/components/language-switch";
import { Header } from "@/components/layout/header";
import { Main } from "@/components/layout/main";
import { ProfileDropdown } from "@/components/profile-dropdown";
import { QuickConnectButton } from "@/components/quick-connect/quick-connect-button";
import { Search } from "@/components/search";
import { ThemeSwitch } from "@/components/theme-switch";
import type { DailyMcpDay } from "./api";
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

type DashboardBatchId = "overview" | "leaderboard" | "dailyModels" | "billing" | "dailyMcp";

const DASHBOARD_BATCH_IDS: readonly DashboardBatchId[] = [
  "overview",
  "leaderboard",
  "dailyModels",
  "billing",
  "dailyMcp",
];

function isDashboardBatchId(value: string): value is DashboardBatchId {
  return (DASHBOARD_BATCH_IDS as readonly string[]).includes(value);
}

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
  const [dailyMcp, setDailyMcp] = useState<DailyMcpDay[]>([]);
  const [loading, setLoading] = useState<Record<DashboardBatchId, boolean>>({
    overview: true,
    leaderboard: true,
    dailyModels: true,
    billing: true,
    dailyMcp: true,
  });
  const [errorMsg, setErrorMsg] = useState<string | null>(null);

  const effectivePollMs =
    preferences.pollingIntervalMs > 0 ? preferences.pollingIntervalMs : 5000;

  useEffect(() => {
    let active = true;
    let current: AbortController | null = null;
    const requests: BatchRequestItem[] = [
      {
        id: "overview",
        op: "stats.overview",
        params: { projectId: "", providerId: "", days: 365 },
      },
      {
        id: "leaderboard",
        op: "stats.leaderboard",
        params: {
          projectId: "",
          providerId: "",
          ...(leaderboardTypeParam ? { modelType: leaderboardTypeParam } : {}),
          days: leaderboardDays,
          sort: leaderboardSort,
        },
      },
      {
        id: "dailyModels",
        op: "stats.dailyModels",
        params: { projectId: "", providerId: "", days: OVERVIEW_DAILY_DAYS },
      },
      {
        id: "billing",
        op: "billing.dashboard",
        params: {
          projectId: null,
          providerId: null,
          ...(preferences.displayCurrency ? { displayCurrency: preferences.displayCurrency } : {}),
          requestUids: [],
        },
      },
      {
        id: "dailyMcp",
        op: "stats.dailyMcp",
        params: { days: OVERVIEW_DAILY_DAYS },
      },
    ];

    const load = () => {
      current?.abort();
      const controller = new AbortController();
      current = controller;
      let hadError = false;
      void streamBatchRead(requests, {
        signal: controller.signal,
        onItem: (item) => {
          if (!active || current !== controller) {
            return;
          }
          if (!isDashboardBatchId(item.id)) {
            return;
          }
          const id = item.id;
          if (item.status !== 200) {
            hadError = true;
            if (id === "billing") {
              setBilling(null);
              setBillingErrorMessage(
                billingError(new Error(batchErrorMessage(item.body, "billing_unavailable"))),
              );
            } else {
              setErrorMsg(batchErrorMessage(item.body, `HTTP ${item.status}`));
            }
            setLoading((prev) => ({ ...prev, [id]: false }));
            return;
          }
          if (id === "overview") {
            setOverview(item.body as OverviewResponse);
          } else if (id === "leaderboard") {
            setLeaderboard(item.body as LeaderboardItem[]);
          } else if (id === "dailyModels") {
            setDailyModels(item.body as DailyModelDay[]);
          } else if (id === "billing") {
            setBilling(item.body as BillingDashboard);
            setBillingErrorMessage("");
          } else {
            setDailyMcp(item.body as DailyMcpDay[]);
          }
          setLoading((prev) => ({ ...prev, [id]: false }));
        },
        onDone: () => {
          if (active && current === controller && !hadError) {
            setErrorMsg(null);
          }
        },
      }).catch((err: unknown) => {
        if (!active || controller.signal.aborted) {
          return;
        }
        setErrorMsg(err instanceof Error ? err.message : "Failed to load data");
        setLoading({ overview: false, leaderboard: false, dailyModels: false, billing: false, dailyMcp: false });
      });
    };

    load();
    const timer = window.setInterval(load, effectivePollMs);
    return () => {
      active = false;
      current?.abort();
      window.clearInterval(timer);
    };
  }, [effectivePollMs, leaderboardSort, leaderboardTypeParam, preferences.displayCurrency]);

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
          loading={loading.overview && !overview}
          billing={billing}
          billingError={billingErrorMessage}
          billingLoading={loading.billing && !billing && !billingErrorMessage}
        />

        <ContributionWall
          days={overview?.days ?? []}
          billing={billing}
          loading={!overview && loading.overview}
        />

        <ModelLeaderboard
          items={leaderboard ?? []}
          sort={leaderboardSort}
          modelType={leaderboardModelType}
          loading={!leaderboard && loading.leaderboard}
          onSortChange={setLeaderboardSort}
          onModelTypeChange={handleLeaderboardModelTypeChange}
        />

        <TokenStackedChart
          daysData={dailyModels ?? []}
          daysWindow={OVERVIEW_DAILY_DAYS}
          loading={!dailyModels && loading.dailyModels}
        />

        <McpDailyCallsChart
          daysData={dailyMcp}
          daysWindow={OVERVIEW_DAILY_DAYS}
          loading={loading.dailyMcp && dailyMcp.length === 0}
        />
      </Main>
    </>
  );
}
