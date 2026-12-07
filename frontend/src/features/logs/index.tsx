import { useCallback, useEffect, useState } from "react";
import { useSearchParams } from "react-router";
import { Pause, Play, RefreshCw } from "lucide-react";
import { useTranslation } from "react-i18next";
import { usePreferences } from "@/context/preferences-provider";
import { useRealtimeSubscription } from "@/hooks/use-realtime-subscription";
import { fetchRecentRequests } from "@/features/dashboard/api";
import type { RecentRequestsResponse } from "@/features/dashboard/types";
import { GithubLink } from "@/components/github-link";
import { LanguageSwitch } from "@/components/language-switch";
import { Header } from "@/components/layout/header";
import { Main } from "@/components/layout/main";
import { ProfileDropdown } from "@/components/profile-dropdown";
import { RealtimeStatusBadge } from "@/components/realtime-status-badge";
import { Search } from "@/components/search";
import { ThemeSwitch } from "@/components/theme-switch";
import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { Button } from "@/components/ui/button";
import { RequestBillingSheet } from "./components/request-billing-sheet";
import { RequestsTable } from "./components/requests-table";

export function RequestLogsPage() {
  const { t } = useTranslation();
  const { preferences } = usePreferences();
  const [searchParams, setSearchParams] = useSearchParams();

  const selectedProject = searchParams.get("project") ?? "";
  const selectedProvider = searchParams.get("provider") ?? "";
  const selectedModel = searchParams.get("model") ?? "";
  const selectedStatus = searchParams.get("status") ?? "";
  const page = Math.max(1, Number(searchParams.get("page") ?? "1") || 1);
  const rawPageSize = Number(searchParams.get("page_size") ?? "");
  const pageSize =
    rawPageSize === 20 || rawPageSize === 50 || rawPageSize === 100
      ? rawPageSize
      : preferences.defaultLogsPageSize;

  const [autoRefresh, setAutoRefresh] = useState(
    preferences.transportMode === "ws" || preferences.pollingIntervalMs > 0,
  );
  const [data, setData] = useState<RecentRequestsResponse | null>(null);
  const [selectedRequestUid, setSelectedRequestUid] = useState<string | null>(null);

  const effectivePollMs =
    preferences.pollingIntervalMs > 0 ? preferences.pollingIntervalMs : 5000;

  useEffect(() => {
    setAutoRefresh(preferences.transportMode === "ws" || preferences.pollingIntervalMs > 0);
  }, [preferences.pollingIntervalMs, preferences.transportMode]);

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

  const { isLiveWs, isRefreshing, lastUpdated, errorMsg, refreshNow } =
    useRealtimeSubscription<RecentRequestsResponse>({
      topic: "stats.recentRequests",
      params: {
        projectId: selectedProject,
        providerId: selectedProvider,
        modelId: selectedModel,
        status: selectedStatus,
        page,
        pageSize,
      },
      pollIntervalMs: effectivePollMs,
      autoRefresh,
      onData: (resp) => {
        setData(resp);
        if (resp.totalPages > 0 && page > resp.totalPages) {
          updateParams((next) => {
            if (resp.totalPages > 1) {
              next.set("page", String(resp.totalPages));
            } else {
              next.delete("page");
            }
          });
        }
      },
      httpFetcher: (signal) =>
        fetchRecentRequests(
          {
            projectId: selectedProject,
            providerId: selectedProvider,
            modelId: selectedModel,
            status: selectedStatus,
            page,
            pageSize,
          },
          signal,
        ),
    });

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

      <Main className="flex flex-1 flex-col gap-4 sm:gap-6">
        <div className="flex flex-wrap items-end justify-between gap-3">
          <div>
            <h1 className="text-2xl font-bold tracking-tight">{t("logs.title")}</h1>
            <p className="text-sm text-muted-foreground">
              {t("logs.subtitle")}
              {lastUpdated ? ` · ${t("logs.updatedAt", { time: lastUpdated })}` : ""}
            </p>
          </div>
          <div className="flex items-center gap-2">
            <Button
              type="button"
              variant={autoRefresh ? "secondary" : "outline"}
              size="sm"
              className="gap-1.5"
              onClick={() => {
                setAutoRefresh((prev) => !prev);
              }}
            >
              {autoRefresh ? (
                <>
                  <Pause className="size-3.5" />
                  {isLiveWs
                    ? t("logs.livePush")
                    : t("logs.polling", {
                        seconds: Math.round((preferences.pollingIntervalMs || 5000) / 1000),
                      })}
                </>
              ) : (
                <>
                  <Play className="size-3.5" />
                  {t("logs.paused")}
                </>
              )}
            </Button>
            <Button
              type="button"
              variant="outline"
              size="sm"
              className="gap-1.5"
              disabled={isRefreshing}
              onClick={refreshNow}
            >
              <RefreshCw className={isRefreshing ? "size-3.5 animate-spin" : "size-3.5"} />
              {t("common.refresh")}
            </Button>
          </div>
        </div>

        {errorMsg ? (
          <Alert variant="destructive">
            <AlertTitle>{t("logs.loadFailed")}</AlertTitle>
            <AlertDescription>{errorMsg}</AlertDescription>
          </Alert>
        ) : null}

        <RequestsTable
          items={data?.items ?? []}
          projects={data?.projects ?? []}
          providers={data?.providers ?? []}
          models={data?.models ?? []}
          selectedProject={selectedProject}
          selectedProvider={selectedProvider}
          selectedModel={selectedModel}
          selectedStatus={selectedStatus}
          page={data?.page ?? page}
          pageSize={data?.pageSize ?? pageSize}
          total={data?.total ?? 0}
          totalPages={data?.totalPages ?? 1}
          isLoading={!data && isRefreshing}
          isFetching={isRefreshing}
          displayCurrency={data?.displayCurrency ?? null}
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
          onStatusChange={(val) => {
            updateParams((next) => {
              if (val) next.set("status", val);
              else next.delete("status");
              next.delete("page");
            });
          }}
          onResetFilters={() => {
            updateParams((next) => {
              next.delete("project");
              next.delete("provider");
              next.delete("model");
              next.delete("status");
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
          onSelectBilling={(uid) => {
            setSelectedRequestUid(uid);
          }}
        />
      </Main>

      <RequestBillingSheet
        requestUid={selectedRequestUid}
        onClose={() => {
          setSelectedRequestUid(null);
        }}
      />
    </>
  );
}
