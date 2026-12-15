import { useTranslation } from "react-i18next";
import { Activity, Coins, ShieldCheck, Wallet } from "lucide-react";
import { currencyFlag, formatCompactCurrencyAmount } from "@/lib/currency";
import { money, type BillingDashboard } from "@/features/logs/api";
import { Card, CardContent, CardHeader, CardTitle } from "@/components/ui/card";
import { Skeleton } from "@/components/ui/skeleton";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip";
import { formatInteger, formatTokens } from "../api";
import type { OverviewSummary } from "../types";

interface DashboardKpiCardsProps {
  summary: OverviewSummary | null;
  loading: boolean;
  billing: BillingDashboard | null;
  billingError: string;
  billingLoading: boolean;
}

function KpiCardSkeleton({ title, icon }: { title: string; icon: React.ReactNode }) {
  return (
    <Card className="gap-4 py-5">
      <CardHeader className="flex flex-row items-center justify-between space-y-0 pb-0">
        <CardTitle className="text-sm font-medium text-muted-foreground">{title}</CardTitle>
        {icon}
      </CardHeader>
      <CardContent className="pt-0">
        <Skeleton className="h-9 w-28" />
        <Skeleton className="mt-4 h-5 w-44" />
      </CardContent>
    </Card>
  );
}

function resolveBillingDisplay(billing: BillingDashboard): {
  currency: string | null;
  compactAmount: string;
  exactSummary: string;
} {
  if (billing.convertedTotal !== null && billing.displayCurrency) {
    return {
      currency: billing.displayCurrency,
      compactAmount: formatCompactCurrencyAmount(billing.convertedTotal),
      exactSummary: money(billing.convertedTotal, billing.displayCurrency),
    };
  }
  if ((billing.displayCurrency || billing.totals.length > 1) && billing.totals.length > 0) {
    return {
      currency: billing.displayCurrency,
      compactAmount: "—",
      exactSummary: billing.totals.map((total) => money(total.amount, total.currency)).join(" · "),
    };
  }
  const primary = billing.totals[0];
  if (primary) {
    return {
      currency: primary.currency,
      compactAmount: formatCompactCurrencyAmount(primary.amount),
      exactSummary: billing.totals.map((t) => money(t.amount, t.currency)).join(" · "),
    };
  }
  return { currency: null, compactAmount: "—", exactSummary: "—" };
}

export function DashboardKpiCards({
  summary,
  loading,
  billing,
  billingError,
  billingLoading,
}: DashboardKpiCardsProps) {
  const { t } = useTranslation();
  const showOverviewSkeleton = loading && !summary;

  const totalRequests = summary?.totalRequests ?? 0;
  const todayRequests = summary?.todayRequests ?? 0;
  const errorRequests = summary?.errorRequests ?? 0;
  const successRate =
    totalRequests > 0
      ? Math.max(0, Math.min(100, ((totalRequests - errorRequests) / totalRequests) * 100))
      : 100;

  const currentRpm = summary?.currentRpm;
  const currentTpm = summary?.currentTpm;
  const hasRealtimeRates =
    typeof currentRpm === "number" && typeof currentTpm === "number";

  return (
    <div className="grid grid-cols-1 gap-4 sm:grid-cols-2 lg:grid-cols-4">
      {/* 1. 今日请求卡 (吸收老项目 RequestCard) */}
      {showOverviewSkeleton ? (
        <KpiCardSkeleton
          title={t("dashboard.kpi.todayRequests")}
          icon={<Activity className="size-4 text-muted-foreground" />}
        />
      ) : (
        <Card className="gap-4 py-5">
          <CardHeader className="flex flex-row items-center justify-between space-y-0 pb-0">
            <CardTitle className="text-sm font-medium text-muted-foreground">
              {t("dashboard.kpi.todayRequests")}
            </CardTitle>
            <Activity className="size-4 text-muted-foreground" />
          </CardHeader>
          <CardContent className="pt-0">
            <div className="mono text-3xl font-bold tracking-tight">
              {formatInteger(todayRequests)}
            </div>
            <div className="mt-4 flex flex-wrap items-center gap-2 text-xs text-muted-foreground">
              {hasRealtimeRates ? (
                <span className="mono flex items-center gap-2">
                  <span>
                    RPM{" "}
                    <span className="font-semibold text-foreground">
                      {currentRpm.toFixed(1)}
                    </span>
                  </span>
                  <span aria-hidden="true">·</span>
                  <span>
                    TPM{" "}
                    <span className="font-semibold text-foreground">
                      {formatTokens(currentTpm)}
                    </span>
                  </span>
                </span>
              ) : (
                <span>
                  {t("dashboard.kpi.total53Weeks", {
                    count: formatInteger(totalRequests) as never,
                  })}
                </span>
              )}
            </div>
          </CardContent>
        </Card>
      )}

      {/* 2. Token 消耗卡 (吸收老项目 TokenCard 三栏竖线分隔布局) */}
      {showOverviewSkeleton ? (
        <KpiCardSkeleton
          title={t("dashboard.kpi.totalTokens")}
          icon={<Coins className="size-4 text-muted-foreground" />}
        />
      ) : (
        <Card className="gap-4 py-5">
          <CardHeader className="flex flex-row items-center justify-between space-y-0 pb-0">
            <CardTitle className="text-sm font-medium text-muted-foreground">
              {t("dashboard.kpi.totalTokens")}
            </CardTitle>
            <Coins className="size-4 text-muted-foreground" />
          </CardHeader>
          <CardContent className="pt-0">
            <Tooltip>
              <TooltipTrigger asChild>
                <div className="mono inline-block cursor-default text-3xl font-bold tracking-tight">
                  {formatTokens(summary?.totalTokens ?? 0)}
                </div>
              </TooltipTrigger>
              <TooltipContent className="mono">
                {formatInteger(summary?.totalTokens ?? 0)} tokens
              </TooltipContent>
            </Tooltip>

            <div className="mt-4 flex items-center gap-3.5 text-left">
              <div className="flex min-w-0 flex-col gap-0.5 leading-tight">
                <span className="text-[10px] text-muted-foreground">
                  {t("dashboard.kpi.input")}
                </span>
                <span className="mono text-sm font-bold">
                  {formatTokens(summary?.inputTokens ?? 0)}
                </span>
              </div>
              <div className="h-6 w-px shrink-0 bg-border" />
              <div className="flex min-w-0 flex-col gap-0.5 leading-tight">
                <span className="text-[10px] text-muted-foreground">
                  {t("dashboard.kpi.output")}
                </span>
                <span className="mono text-sm font-bold">
                  {formatTokens(summary?.outputTokens ?? 0)}
                </span>
              </div>
              <div className="h-6 w-px shrink-0 bg-border" />
              <div
                className="flex min-w-0 flex-col gap-0.5 leading-tight"
                title={`${formatTokens(summary?.cacheReadTokens ?? 0)} tokens`}
              >
                <span className="text-[10px] text-muted-foreground">
                  {t("dashboard.kpi.cacheHit")}
                </span>
                <span className="mono text-sm font-bold">
                  {(summary?.cacheHitRate ?? 0).toFixed(1)}%
                </span>
              </div>
            </div>
          </CardContent>
        </Card>
      )}

      {/* 3. 请求成功率卡 (吸收老项目 SuccessRateCard) */}
      {showOverviewSkeleton ? (
        <KpiCardSkeleton
          title={t("dashboard.kpi.successRate")}
          icon={<ShieldCheck className="size-4 text-muted-foreground" />}
        />
      ) : (
        <Card className="gap-4 py-5">
          <CardHeader className="flex flex-row items-center justify-between space-y-0 pb-0">
            <CardTitle className="text-sm font-medium text-muted-foreground">
              {t("dashboard.kpi.successRate")}
            </CardTitle>
            <ShieldCheck className="size-4 text-muted-foreground" />
          </CardHeader>
          <CardContent className="pt-0">
            <div className="flex items-baseline">
              <span className="mono text-3xl font-bold tracking-tight">
                {successRate.toFixed(1)}
              </span>
              <span className="mono ml-1 text-xl font-bold text-muted-foreground">%</span>
            </div>

            <div className="mt-4 flex flex-col gap-1.5">
              <div className="h-1.5 w-full overflow-hidden rounded-full bg-secondary">
                <div
                  className="h-full rounded-full bg-foreground/75 transition-all duration-300"
                  style={{ width: `${Math.max(0, Math.min(100, successRate)).toFixed(1)}%` }}
                />
              </div>
              <div className="flex items-center justify-between text-[11px] text-muted-foreground">
                <span>
                  <span className="mono font-medium text-foreground">
                    {formatInteger(errorRequests)}
                  </span>{" "}
                  {t("dashboard.kpi.errors")}
                </span>
                <span>
                  <span className="mono font-medium text-foreground">
                    {formatInteger(totalRequests)}
                  </span>{" "}
                  {t("dashboard.kpi.totalReqs")}
                </span>
              </div>
            </div>
          </CardContent>
        </Card>
      )}

      {/* 4. 周期消费卡 */}
      {billingLoading && !billing ? (
        <KpiCardSkeleton
          title={t("dashboard.kpi.periodSpend")}
          icon={<Wallet className="size-4 text-muted-foreground" />}
        />
      ) : (
        <Card className="gap-4 py-5">
          <CardHeader className="flex flex-row items-center justify-between space-y-0 pb-0">
            <CardTitle className="text-sm font-medium text-muted-foreground">
              {t("dashboard.kpi.periodSpend")}
            </CardTitle>
            <Wallet className="size-4 text-muted-foreground" />
          </CardHeader>
          <CardContent className="pt-0">
            {billing ? (
              (() => {
                const display = resolveBillingDisplay(billing);
                if (!display.currency) {
                  return (
                    <div className="mono text-3xl font-bold tracking-tight text-muted-foreground">
                      —
                    </div>
                  );
                }
                const flag = currencyFlag(display.currency);
                return (
                  <Tooltip>
                    <TooltipTrigger asChild>
                      <div className="inline-flex cursor-default items-baseline gap-2">
                        <span className="inline-flex items-center gap-1.5 text-lg font-semibold text-muted-foreground">
                          {flag ? (
                            <span className="text-xl leading-none" aria-hidden="true">
                              {flag}
                            </span>
                          ) : null}
                          <span className="mono">{display.currency}</span>
                        </span>
                        <span className="mono text-3xl font-bold tracking-tight text-foreground">
                          {display.compactAmount}
                        </span>
                      </div>
                    </TooltipTrigger>
                    <TooltipContent className="mono">{display.exactSummary}</TooltipContent>
                  </Tooltip>
                );
              })()
            ) : (
              <div className="mono text-3xl font-bold tracking-tight text-muted-foreground">
                —
              </div>
            )}

            <div className="mt-4 flex items-center justify-between gap-2 text-xs text-muted-foreground">
              <span className="mono">
                {billing
                  ? t("dashboard.kpi.unpricedCount", {
                      count: formatInteger(billing.unpriced) as never,
                    })
                  : billingError || t("dashboard.kpi.noBillingData")}
              </span>
            </div>
          </CardContent>
        </Card>
      )}
    </div>
  );
}
