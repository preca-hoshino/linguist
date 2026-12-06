import { Activity, Coins, ShieldCheck, Wallet } from "lucide-react";
import { money, type BillingDashboard } from "@/features/logs/api";
import { LobeIcon } from "@/components/lobe-icon";
import { Badge } from "@/components/ui/badge";
import { Card, CardContent, CardHeader, CardTitle } from "@/components/ui/card";
import { Skeleton } from "@/components/ui/skeleton";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip";
import { formatInteger, formatLatencyParts, formatTokens } from "../api";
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

function formatBillingSummary(billing: BillingDashboard): string {
  if (billing.convertedTotal !== null && billing.displayCurrency) {
    const hasForeign = billing.totals.some((total) => total.currency !== billing.displayCurrency);
    return `${hasForeign ? "≈ " : ""}${money(billing.convertedTotal, billing.displayCurrency)}`;
  }
  if (billing.totals.length > 0) {
    return billing.totals.map((total) => money(total.amount, total.currency)).join(" · ");
  }
  return "—";
}

export function DashboardKpiCards({
  summary,
  loading,
  billing,
  billingError,
  billingLoading,
}: DashboardKpiCardsProps) {
  const showOverviewSkeleton = loading && !summary;

  const totalRequests = summary?.totalRequests ?? 0;
  const errorRequests = summary?.errorRequests;
  const hasHealthMetrics = typeof errorRequests === "number";
  const successRate =
    hasHealthMetrics && totalRequests > 0
      ? Math.max(0, Math.min(100, ((totalRequests - errorRequests) / totalRequests) * 100))
      : hasHealthMetrics
        ? 100
        : (summary?.cacheHitRate ?? 0);

  const latency = formatLatencyParts(summary?.avgTtftMs);
  const decodeTps = summary?.avgDecodeTps;
  const currentRpm = summary?.currentRpm;
  const currentTpm = summary?.currentTpm;
  const hasRealtimeRates =
    typeof currentRpm === "number" && typeof currentTpm === "number";

  return (
    <div className="grid grid-cols-1 gap-4 sm:grid-cols-2 lg:grid-cols-4">
      {/* 1. 请求总览卡 (吸收老项目 RequestCard) */}
      {showOverviewSkeleton ? (
        <KpiCardSkeleton
          title="请求总数"
          icon={<Activity className="size-4 text-muted-foreground" />}
        />
      ) : (
        <Card className="gap-4 py-5">
          <CardHeader className="flex flex-row items-center justify-between space-y-0 pb-0">
            <CardTitle className="text-sm font-medium text-muted-foreground">请求总数</CardTitle>
            <Activity className="size-4 text-muted-foreground" />
          </CardHeader>
          <CardContent className="pt-0">
            <div className="mono text-3xl font-bold tracking-tight">
              {formatInteger(totalRequests)}
            </div>
            <div className="mt-4 flex flex-wrap items-center gap-2 text-xs text-muted-foreground">
              <Badge variant="secondary" className="mono text-[11px]">
                {summary?.activeStreakDays ?? 0}d 连续活跃
              </Badge>
              {hasRealtimeRates ? (
                <span className="mono flex items-center gap-1.5">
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
                <span>近 53 周累计请求</span>
              )}
            </div>
          </CardContent>
        </Card>
      )}

      {/* 2. Token 消耗卡 (吸收老项目 TokenCard 三栏竖线分隔布局) */}
      {showOverviewSkeleton ? (
        <KpiCardSkeleton
          title="Token 总消耗"
          icon={<Coins className="size-4 text-muted-foreground" />}
        />
      ) : (
        <Card className="gap-4 py-5">
          <CardHeader className="flex flex-row items-center justify-between space-y-0 pb-0">
            <CardTitle className="text-sm font-medium text-muted-foreground">Token 总消耗</CardTitle>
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
                <span className="text-[10px] text-muted-foreground">输入</span>
                <span className="mono text-sm font-bold">
                  {formatTokens(summary?.inputTokens ?? 0)}
                </span>
              </div>
              <div className="h-6 w-px shrink-0 bg-border" />
              <div className="flex min-w-0 flex-col gap-0.5 leading-tight">
                <span className="text-[10px] text-muted-foreground">输出</span>
                <span className="mono text-sm font-bold">
                  {formatTokens(summary?.outputTokens ?? 0)}
                </span>
              </div>
              <div className="h-6 w-px shrink-0 bg-border" />
              <div className="flex min-w-0 flex-col gap-0.5 leading-tight">
                <span className="text-[10px] text-muted-foreground">缓存命中</span>
                <span className="mono text-sm font-bold">
                  {formatTokens(summary?.cacheReadTokens ?? 0)}
                </span>
              </div>
            </div>
          </CardContent>
        </Card>
      )}

      {/* 3. 服务健康度 / 延迟卡 (吸收老项目 SuccessRateCard + LatencyCard) */}
      {showOverviewSkeleton ? (
        <KpiCardSkeleton
          title={hasHealthMetrics ? "服务健康度" : "缓存命中率"}
          icon={<ShieldCheck className="size-4 text-muted-foreground" />}
        />
      ) : (
        <Card className="gap-4 py-5">
          <CardHeader className="flex flex-row items-center justify-between space-y-0 pb-0">
            <CardTitle className="text-sm font-medium text-muted-foreground">
              {hasHealthMetrics ? "请求成功率" : "缓存命中率"}
            </CardTitle>
            <ShieldCheck className="size-4 text-muted-foreground" />
          </CardHeader>
          <CardContent className="pt-0">
            <div className="flex items-baseline justify-between gap-2">
              <div className="flex items-baseline">
                <span className="mono text-3xl font-bold tracking-tight">
                  {successRate.toFixed(1)}
                </span>
                <span className="mono ml-1 text-xl font-bold text-muted-foreground">%</span>
              </div>
              {latency.value !== "—" ? (
                <div className="mono text-xs text-muted-foreground">
                  TTFT{" "}
                  <span className="font-semibold text-foreground">
                    {latency.value}
                    {latency.unit}
                  </span>
                </div>
              ) : null}
            </div>

            <div className="mt-4 flex flex-col gap-1.5">
              <div className="h-1.5 w-full overflow-hidden rounded-full bg-secondary">
                <div
                  className="h-full rounded-full bg-foreground/75 transition-all duration-300"
                  style={{ width: `${Math.max(0, Math.min(100, successRate)).toFixed(1)}%` }}
                />
              </div>
              <div className="mono flex items-center justify-between text-[11px] text-muted-foreground">
                {hasHealthMetrics ? (
                  <>
                    <span>{formatInteger(errorRequests)} 异常</span>
                    <span>
                      {typeof decodeTps === "number" && decodeTps > 0
                        ? `${decodeTps.toFixed(1)} tok/s`
                        : `${formatInteger(totalRequests)} 总请求`}
                    </span>
                  </>
                ) : (
                  <>
                    <span>命中 {formatTokens(summary?.cacheReadTokens ?? 0)}</span>
                    <span>输入 {formatTokens(summary?.inputTokens ?? 0)}</span>
                  </>
                )}
              </div>
            </div>
          </CardContent>
        </Card>
      )}

      {/* 4. 周期消费 + 最常用模型卡 */}
      {billingLoading && !billing ? (
        <KpiCardSkeleton
          title="周期消费"
          icon={<Wallet className="size-4 text-muted-foreground" />}
        />
      ) : (
        <Card className="gap-4 py-5">
          <CardHeader className="flex flex-row items-center justify-between space-y-0 pb-0">
            <CardTitle className="text-sm font-medium text-muted-foreground">周期消费</CardTitle>
            <Wallet className="size-4 text-muted-foreground" />
          </CardHeader>
          <CardContent className="pt-0">
            {billing ? (
              <div
                className="mono truncate text-3xl font-bold tracking-tight"
                title={formatBillingSummary(billing)}
              >
                {formatBillingSummary(billing)}
              </div>
            ) : (
              <div className="mono text-3xl font-bold tracking-tight text-muted-foreground">
                —
              </div>
            )}

            <div className="mt-4 flex items-center justify-between gap-2 text-xs text-muted-foreground">
              <span className="mono shrink-0">
                {billing
                  ? `未计价 ${formatInteger(billing.unpriced)}`
                  : billingError || "暂无账单数据"}
              </span>
              {summary?.topModel ? (
                <div
                  className="flex min-w-0 items-center gap-1.5 rounded-md border bg-muted/40 px-1.5 py-0.5"
                  title={`最常用: ${summary.topModel.modelName}`}
                >
                  <LobeIcon
                    slug={summary.topModel.modelIcon}
                    label={summary.topModel.modelName}
                    size={13}
                  />
                  <span className="truncate text-[11px] font-medium text-foreground">
                    {summary.topModel.modelName}
                  </span>
                </div>
              ) : null}
            </div>
          </CardContent>
        </Card>
      )}
    </div>
  );
}
