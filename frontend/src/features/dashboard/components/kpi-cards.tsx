import type { ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { Activity, Coins, ShieldCheck, Wallet } from "lucide-react";
import { currencyFlag, formatCompactCurrencyAmount } from "@/lib/currency";
import { money, type BillingDashboard } from "@/features/logs/api";
import { Card } from "@/components/ui/card";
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

function KpiCell({
  title,
  icon,
  children,
}: {
  title: string;
  icon: ReactNode;
  children: ReactNode;
}) {
  return (
    <div className="flex min-w-0 flex-col bg-card p-4 sm:p-6">
      <div className="flex items-center justify-between gap-2">
        <span className="truncate text-xs font-medium text-muted-foreground sm:text-sm">{title}</span>
        <span className="shrink-0 text-muted-foreground [&_svg]:size-4">{icon}</span>
      </div>
      <div className="mt-3 flex flex-1 flex-col justify-end">{children}</div>
    </div>
  );
}

function KpiCellSkeleton({ title, icon }: { title: string; icon: ReactNode }) {
  return (
    <KpiCell title={title} icon={icon}>
      <Skeleton className="h-8 w-28" />
      <Skeleton className="mt-4 h-5 w-44 max-w-full" />
    </KpiCell>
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

const NUMBER_CLASS = "mono text-3xl leading-none font-semibold tracking-tight tabular-nums";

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
    <Card className="gap-0 overflow-hidden py-0">
      <div className="grid grid-cols-1 gap-px bg-border sm:grid-cols-2 xl:grid-cols-4">
        {/* 1. 今日请求 */}
        {showOverviewSkeleton ? (
          <KpiCellSkeleton
            title={t("dashboard.kpi.todayRequests")}
            icon={<Activity />}
          />
        ) : (
          <KpiCell title={t("dashboard.kpi.todayRequests")} icon={<Activity />}>
            <div className={NUMBER_CLASS}>{formatInteger(todayRequests)}</div>
            <div className="mt-4 flex flex-wrap items-center gap-2 text-xs text-muted-foreground">
              {hasRealtimeRates ? (
                <span className="mono flex items-center gap-2">
                  <span>
                    RPM{" "}
                    <span className="font-medium text-foreground">
                      {currentRpm.toFixed(1)}
                    </span>
                  </span>
                  <span aria-hidden="true">·</span>
                  <span>
                    TPM{" "}
                    <span className="font-medium text-foreground">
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
          </KpiCell>
        )}

        {/* 2. Token 消耗 */}
        {showOverviewSkeleton ? (
          <KpiCellSkeleton
            title={t("dashboard.kpi.totalTokens")}
            icon={<Coins />}
          />
        ) : (
          <KpiCell title={t("dashboard.kpi.totalTokens")} icon={<Coins />}>
            <Tooltip>
              <TooltipTrigger asChild>
                <div className={`${NUMBER_CLASS} inline-block w-fit cursor-default`}>
                  {formatTokens(summary?.totalTokens ?? 0)}
                </div>
              </TooltipTrigger>
              <TooltipContent className="mono">
                {formatInteger(summary?.totalTokens ?? 0)} tokens
              </TooltipContent>
            </Tooltip>

            <div className="mt-4 flex items-center gap-3.5 text-left">
              <div className="flex min-w-0 flex-col gap-0.5 leading-tight">
                <span className="text-[11px] whitespace-nowrap text-muted-foreground">
                  {t("dashboard.kpi.input")}
                </span>
                <span className="mono text-sm font-medium whitespace-nowrap tabular-nums">
                  {formatTokens(summary?.inputTokens ?? 0)}
                </span>
              </div>
              <div className="h-6 w-px shrink-0 bg-border" />
              <div className="flex min-w-0 flex-col gap-0.5 leading-tight">
                <span className="text-[11px] whitespace-nowrap text-muted-foreground">
                  {t("dashboard.kpi.output")}
                </span>
                <span className="mono text-sm font-medium whitespace-nowrap tabular-nums">
                  {formatTokens(summary?.outputTokens ?? 0)}
                </span>
              </div>
              <div className="h-6 w-px shrink-0 bg-border" />
              <div
                className="flex min-w-0 flex-col gap-0.5 leading-tight"
                title={`${formatTokens(summary?.cacheReadTokens ?? 0)} tokens`}
              >
                <span className="text-[11px] whitespace-nowrap text-muted-foreground">
                  {t("dashboard.kpi.cacheHit")}
                </span>
                <span className="mono text-sm font-medium whitespace-nowrap tabular-nums">
                  {(summary?.cacheHitRate ?? 0).toFixed(1)}%
                </span>
              </div>
            </div>
          </KpiCell>
        )}

        {/* 3. 请求成功率 */}
        {showOverviewSkeleton ? (
          <KpiCellSkeleton
            title={t("dashboard.kpi.successRate")}
            icon={<ShieldCheck />}
          />
        ) : (
          <KpiCell title={t("dashboard.kpi.successRate")} icon={<ShieldCheck />}>
            <div className="flex items-baseline">
              <span className={NUMBER_CLASS}>{successRate.toFixed(1)}</span>
              <span className="mono ml-1 text-lg font-medium text-muted-foreground">%</span>
            </div>

            <div className="mt-4 flex flex-col gap-1.5">
              <div className="h-1.5 w-full overflow-hidden rounded-full bg-secondary">
                <div
                  className="h-full rounded-full bg-foreground/80 transition-all duration-300"
                  style={{ width: `${Math.max(0, Math.min(100, successRate)).toFixed(1)}%` }}
                />
              </div>
              <div className="flex items-center justify-between gap-2 text-[11px] text-muted-foreground">
                <span>
                  <span className="mono font-medium text-foreground tabular-nums">
                    {formatInteger(errorRequests)}
                  </span>{" "}
                  {t("dashboard.kpi.errors")}
                </span>
                <span>
                  <span className="mono font-medium text-foreground tabular-nums">
                    {formatInteger(totalRequests)}
                  </span>{" "}
                  {t("dashboard.kpi.totalReqs")}
                </span>
              </div>
            </div>
          </KpiCell>
        )}

        {/* 4. 周期消费 */}
        {billingLoading && !billing ? (
          <KpiCellSkeleton
            title={t("dashboard.kpi.periodSpend")}
            icon={<Wallet />}
          />
        ) : (
          <KpiCell title={t("dashboard.kpi.periodSpend")} icon={<Wallet />}>
            {billing ? (
              (() => {
                const display = resolveBillingDisplay(billing);
                if (!display.currency) {
                  return (
                    <div className={`${NUMBER_CLASS} text-muted-foreground`}>—</div>
                  );
                }
                const flag = currencyFlag(display.currency);
                return (
                  <Tooltip>
                    <TooltipTrigger asChild>
                      <div className="inline-flex w-fit cursor-default flex-wrap items-baseline gap-x-2">
                        <span className="inline-flex items-center gap-1.5 text-lg font-medium text-muted-foreground">
                          {flag ? (
                            <span className="text-xl leading-none" aria-hidden="true">
                              {flag}
                            </span>
                          ) : null}
                          <span className="mono">{display.currency}</span>
                        </span>
                        <span className={NUMBER_CLASS}>{display.compactAmount}</span>
                      </div>
                    </TooltipTrigger>
                    <TooltipContent className="mono">{display.exactSummary}</TooltipContent>
                  </Tooltip>
                );
              })()
            ) : (
              <div className={`${NUMBER_CLASS} text-muted-foreground`}>—</div>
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
          </KpiCell>
        )}
      </div>
    </Card>
  );
}
