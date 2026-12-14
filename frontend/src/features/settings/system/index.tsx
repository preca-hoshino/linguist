import { useState } from "react";
import { useTranslation } from "react-i18next";
import { ExternalLink, RefreshCw } from "lucide-react";
import { usePreferences } from "@/context/preferences-provider";
import { useRealtimeSubscription } from "@/hooks/use-realtime-subscription";
import { getCatalogStatus } from "@/features/catalog/api";
import type { CatalogStatus } from "@/features/catalog/types";
import {
  fetchRuntimeMonitoring,
  formatBytes,
  formatUptime,
} from "@/features/monitoring/api";
import type {
  RuntimeMonitoringDelta,
  RuntimeMonitoringResponse,
} from "@/features/monitoring/types";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from "@/components/ui/card";
import { Skeleton } from "@/components/ui/skeleton";
import { ContentSection } from "../components/content-section";

export function SystemSettings() {
  const { t } = useTranslation();
  const { preferences } = usePreferences();
  const [status, setStatus] = useState<CatalogStatus | null>(null);
  const [runtime, setRuntime] = useState<RuntimeMonitoringResponse | null>(null);
  const pollMs = preferences.pollingIntervalMs > 0 ? preferences.pollingIntervalMs : 5000;

  const statusSub = useRealtimeSubscription<CatalogStatus>({
    topic: "catalog.status",
    pollIntervalMs: pollMs,
    onData: (data) => {
      setStatus(data);
    },
    httpFetcher: (signal) => getCatalogStatus(signal),
  });

  const runtimeSub = useRealtimeSubscription<RuntimeMonitoringResponse | RuntimeMonitoringDelta>({
    topic: "monitoring.runtime",
    params: { window: "15m" },
    pollIntervalMs: pollMs,
    onData: (payload, mode) => {
      if (mode === "delta") {
        const delta = payload as RuntimeMonitoringDelta;
        setRuntime((prev) => ({
          window: delta.window,
          intervalSecs: delta.intervalSecs,
          snapshot: delta.snapshot,
          channels: delta.channels,
          samples: prev?.samples ?? [],
        }));
      } else {
        setRuntime(payload as RuntimeMonitoringResponse);
      }
    },
    httpFetcher: (signal) => fetchRuntimeMonitoring("15m", signal),
  });

  const loading = statusSub.isRefreshing || runtimeSub.isRefreshing;
  const snap = runtime?.snapshot;
  const revSynced = status ? status.revision === status.loadedRevision : true;

  return (
    <ContentSection
      title={t("settings.system.title")}
      desc={t("settings.system.desc")}
    >
      <div className="space-y-6">
        <div className="flex items-center justify-between">
          <span className="text-xs text-muted-foreground">
            {statusSub.isLiveWs ? t("settings.system.liveWsLabel") : t("settings.system.httpPollLabel")}
          </span>
          <Button
            type="button"
            variant="outline"
            size="sm"
            className="gap-1.5"
            onClick={() => {
              statusSub.refreshNow();
              runtimeSub.refreshNow();
            }}
            disabled={loading}
          >
            <RefreshCw className={loading ? "size-3.5 animate-spin" : "size-3.5"} />
            {t("settings.system.refreshBtn")}
          </Button>
        </div>

        <Card>
          <CardHeader className="flex flex-row items-center justify-between space-y-0">
            <div>
              <CardTitle className="text-base">{t("settings.system.catalogTitle")}</CardTitle>
              <CardDescription>{t("settings.system.catalogDesc")}</CardDescription>
            </div>
            {status ? (
              <Badge variant={revSynced ? "secondary" : "destructive"}>
                {revSynced ? t("settings.system.synced") : t("settings.system.pendingSync")}
              </Badge>
            ) : null}
          </CardHeader>
          <CardContent>
            {loading && !status ? (
              <Skeleton className="h-20 w-full" />
            ) : (
              <dl className="grid grid-cols-2 gap-3 text-sm sm:grid-cols-3">
                <div className="rounded-lg border p-3">
                  <dt className="text-xs text-muted-foreground">{t("settings.system.dbRevision")}</dt>
                  <dd className="mono mt-1 font-semibold">r{status?.revision ?? "—"}</dd>
                </div>
                <div className="rounded-lg border p-3">
                  <dt className="text-xs text-muted-foreground">{t("settings.system.loadedRevision")}</dt>
                  <dd className="mono mt-1 font-semibold">r{status?.loadedRevision ?? "—"}</dd>
                </div>
                <div className="rounded-lg border p-3 col-span-2 sm:col-span-1">
                  <dt className="text-xs text-muted-foreground">{t("settings.system.writeMode")}</dt>
                  <dd className="mono mt-1 font-semibold">{status?.writeMode ?? "postgres"}</dd>
                </div>
              </dl>
            )}
            {status?.syncError ? (
              <p className="mt-3 text-xs text-destructive">
                {t("settings.system.syncError", { error: status.syncError })}
              </p>
            ) : null}
          </CardContent>
        </Card>

        <Card>
          <CardHeader>
            <CardTitle className="text-base">{t("settings.system.runtimeTitle")}</CardTitle>
            <CardDescription>{t("settings.system.runtimeDesc")}</CardDescription>
          </CardHeader>
          <CardContent>
            {loading && !snap ? (
              <Skeleton className="h-28 w-full" />
            ) : (
              <dl className="grid grid-cols-2 gap-3 text-sm sm:grid-cols-3">
                <div className="rounded-lg border p-3">
                  <dt className="text-xs text-muted-foreground">{t("settings.system.uptime")}</dt>
                  <dd className="mono mt-1 font-semibold">
                    {snap ? formatUptime(snap.uptimeSecs) : "—"}
                  </dd>
                </div>
                <div className="rounded-lg border p-3">
                  <dt className="text-xs text-muted-foreground">{t("settings.system.rssMemory")}</dt>
                  <dd className="mono mt-1 font-semibold">
                    {snap ? formatBytes(snap.rssBytes) : "—"}
                  </dd>
                </div>
                <div className="rounded-lg border p-3">
                  <dt className="text-xs text-muted-foreground">{t("settings.system.pgPool")}</dt>
                  <dd className="mono mt-1 font-semibold">
                    {snap ? `${snap.pgPoolSize - snap.pgPoolIdle} / ${snap.pgPoolSize}` : "—"}
                  </dd>
                </div>
                <div className="rounded-lg border p-3">
                  <dt className="text-xs text-muted-foreground">{t("settings.system.activeSseWs")}</dt>
                  <dd className="mono mt-1 font-semibold">
                    {snap ? `${snap.activeSseStreams} / ${snap.activeWsConnections ?? 0}` : "—"}
                  </dd>
                </div>
                <div className="rounded-lg border p-3">
                  <dt className="text-xs text-muted-foreground">{t("settings.system.redisCache")}</dt>
                  <dd className="mt-1 font-semibold">
                    {snap
                      ? snap.redisEnabled
                        ? snap.redisConnected
                          ? t("settings.system.redisConnected")
                          : t("settings.system.redisDisconnected")
                        : t("settings.system.redisDisabled")
                      : "—"}
                  </dd>
                </div>
                <div className="rounded-lg border p-3">
                  <dt className="text-xs text-muted-foreground">{t("settings.system.platform")}</dt>
                  <dd className="mono mt-1 text-xs">{snap?.os ?? "—"}</dd>
                </div>
              </dl>
            )}
          </CardContent>
        </Card>

        <Card>
          <CardHeader>
            <CardTitle className="text-base">{t("settings.system.noticesTitle")}</CardTitle>
            <CardDescription>{t("settings.system.noticesDesc")}</CardDescription>
          </CardHeader>
          <CardContent>
            <Button variant="outline" size="sm" asChild>
              <a href="/third-party-notices.txt" target="_blank" rel="noreferrer" className="gap-2">
                {t("settings.system.viewNotices")}
                <ExternalLink className="size-3.5" />
              </a>
            </Button>
          </CardContent>
        </Card>
      </div>
    </ContentSection>
  );
}
