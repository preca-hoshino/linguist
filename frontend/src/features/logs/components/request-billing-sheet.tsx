import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { ChevronLeft, ChevronRight, Receipt } from "lucide-react";
import { useErrorToast } from "@/hooks/use-error-toast";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from "@/components/ui/card";
import { ScrollArea } from "@/components/ui/scroll-area";
import {
  Sheet,
  SheetContent,
  SheetDescription,
  SheetHeader,
  SheetTitle,
} from "@/components/ui/sheet";
import { Skeleton } from "@/components/ui/skeleton";
import {
  billingError,
  billingStatus,
  getBillingAttempts,
  money,
  type BillingAttempt,
  type BillingAttemptGroup,
} from "../api";

function detailValue(details: Record<string, unknown> | null, key: string): string {
  const value = details?.[key];
  return typeof value === "string" || typeof value === "number" ? String(value) : "—";
}

function tierDetails(details: Record<string, unknown> | null): Record<string, unknown> | null {
  const tier = details?.tier;
  return typeof tier === "object" && tier !== null && !Array.isArray(tier)
    ? (tier as Record<string, unknown>)
    : null;
}

interface ReceiptLineItem {
  label: string;
  category?: string;
  unitPrice?: string;
  quantity?: string;
  amount: string;
}

function receiptItems(details: Record<string, unknown> | null): ReceiptLineItem[] {
  const raw = details?.items;
  if (!Array.isArray(raw)) return [];
  return raw.filter(
    (item): item is ReceiptLineItem =>
      typeof item === "object" && item !== null && "label" in item && "amount" in item,
  );
}

function AttemptCard({ item }: { item: BillingAttempt }) {
  const { t } = useTranslation();
  const tier = tierDetails(item.details);
  const items = receiptItems(item.details);
  const statusOk = item.statusCode >= 200 && item.statusCode < 400;

  return (
    <Card className="gap-3 py-4">
      <CardHeader className="px-4 py-0">
        <div className="flex items-center justify-between gap-2">
          <CardTitle className="text-sm font-semibold">
            {t("logsExtras.sheet.attemptTitle", {
              index: item.attemptIndex,
              provider: item.providerName,
              model: item.modelName,
            })}
          </CardTitle>
          <Badge variant={statusOk ? "success" : "destructive"} className="mono text-[11px]">
            HTTP {item.statusCode}
          </Badge>
        </div>
        <CardDescription className="mono text-xs">
          {item.amount === null
            ? billingStatus(item.billingStatus)
            : `${item.billingStatus === "estimated" ? t("logsExtras.sheet.estimatedPrefix") : ""}${money(item.amount, item.currency)}`}
        </CardDescription>
      </CardHeader>

      <CardContent className="space-y-3 px-4 py-0 text-xs">
        {item.billingStatus === "estimated" && item.details?.source ? (
          <p className="text-muted-foreground">
            {t("logsExtras.sheet.estimatedSource", {
              source: detailValue(item.details, "source"),
            })}
          </p>
        ) : null}

        {item.details?.error ? (
          <div className="mono rounded-md border border-destructive/30 bg-destructive/10 px-3 py-2 text-xs text-destructive">
            {detailValue(item.details, "error")}
          </div>
        ) : null}

        {items.length > 0 ? (
          <div className="grid grid-cols-1 gap-2 sm:grid-cols-2">
            {items.map((line, idx) => (
              <div key={`${line.label}-${idx}`} className="rounded-md border bg-muted/30 p-2.5">
                <div className="font-medium">{line.label}</div>
                <div className="mono mt-1 text-muted-foreground">{line.quantity ?? "—"}</div>
                <div className="text-muted-foreground">
                  {line.unitPrice
                    ? t("logsExtras.sheet.unitPrice", { price: line.unitPrice })
                    : (line.category ?? "—")}
                </div>
                <div className="mono mt-1 font-semibold">{money(line.amount, item.currency)}</div>
              </div>
            ))}
          </div>
        ) : null}

        {items.length === 0 && tier ? (
          <div className="space-y-2">
            <p className="text-muted-foreground">
              {t("logsExtras.sheet.tierDesc", {
                min: detailValue(tier, "minInputTokens"),
                currency: item.currency ?? "",
              })}
            </p>
            <div className="grid grid-cols-2 gap-2">
              {(
                [
                  [t("logsExtras.sheet.inputTokens"), "inputTokens", "inputAmount", "inputPrice"],
                  [t("logsExtras.sheet.outputTokens"), "outputTokens", "outputAmount", "outputPrice"],
                  [t("logsExtras.sheet.cacheReadTokens"), "cacheReadTokens", "cacheReadAmount", "cacheReadPrice"],
                  [t("logsExtras.sheet.cacheWriteTokens"), "cacheWriteTokens", "cacheWriteAmount", "cacheWritePrice"],
                ] as const
              ).map(([label, tokens, amount, price]) => {
                const resolvedPrice =
                  detailValue(tier, price) === "—" &&
                  (price === "cacheReadPrice" ||
                    (price === "cacheWritePrice" && tier.cacheWriteMode === "input"))
                    ? detailValue(tier, "inputPrice")
                    : detailValue(tier, price);
                const rawAmount = detailValue(item.details, amount);
                return (
                  <div key={label} className="rounded-md border bg-muted/30 p-2.5">
                    <div className="font-medium">{label}</div>
                    <div className="mono text-muted-foreground">
                      {t("logsExtras.sheet.tokenUnit", { count: detailValue(item.details, tokens) as never })}
                    </div>
                    <div className="text-muted-foreground">
                      {t("logsExtras.sheet.unitPrice", { price: resolvedPrice })}
                    </div>
                    <div className="mono mt-0.5 font-semibold">
                      {money(rawAmount === "—" ? null : rawAmount, item.currency)}
                    </div>
                  </div>
                );
              })}
            </div>
          </div>
        ) : null}
      </CardContent>
    </Card>
  );
}

interface RequestBillingSheetProps {
  probe?: import("@/features/dashboard/types").RecentRequestItem["probe"];
  requestUid: string | null;
  onClose: () => void;
}

export function RequestBillingSheet({ requestUid, probe, onClose }: RequestBillingSheetProps) {
  const { t } = useTranslation();
  const [result, setResult] = useState<{
    uid: string;
    page: number;
    group: BillingAttemptGroup;
  } | null>(null);
  const [error, setError] = useState("");
  const [page, setPage] = useState(1);

  useEffect(() => {
    setPage(1);
    setError("");
  }, [requestUid]);

  useEffect(() => {
    if (!requestUid) return;
    const controller = new AbortController();
    void getBillingAttempts(requestUid, page, controller.signal)
      .then((value) => {
        setResult({ uid: requestUid, page, group: value });
        setError("");
      })
      .catch((reason: unknown) => {
        if (!controller.signal.aborted) {
          setResult(null);
          setError(billingError(reason));
        }
      });
    return () => {
      controller.abort();
    };
  }, [requestUid, page]);

  const group =
    requestUid && result?.uid === requestUid && result.page === page ? result.group : null;

  useErrorToast(t("logsExtras.sheet.loadFailed"), error);

  const probeStatusLabel = probe
    ? t(`catalogExtras.health.${probe.status}` as never)
    : "";

  return (
    <Sheet
      open={Boolean(requestUid)}
      onOpenChange={(open) => {
        if (!open) onClose();
      }}
    >
      <SheetContent className="flex w-full flex-col sm:max-w-xl">
        <SheetHeader className="border-b pb-4">
          <SheetTitle className="flex items-center gap-2">
            <Receipt className="size-4 text-primary" />
            {probe ? t("logsExtras.sheet.probeTitle") : t("logsExtras.sheet.billingTitle")}
          </SheetTitle>
          <SheetDescription className="mono text-xs break-all">
            {requestUid ?? ""}
          </SheetDescription>
        </SheetHeader>

        <ScrollArea className="flex-1 px-4 py-4">
          <div className="space-y-4">
            {probe && (
              <section className="space-y-2 rounded-lg border p-4 text-sm">
                <p className="font-medium">{t("logsExtras.sheet.systemProbeHeading")}</p>
                <p>{t("logsExtras.sheet.probeResult", { status: probeStatusLabel })}</p>
                {probe.reasons.length > 0 && (
                  <p>
                    {t("logsExtras.sheet.probeReasons", {
                      reasons: probe.reasons
                        .map((k) =>
                          t(`logsExtras.sheet.reasons.${k}` as never, { defaultValue: k }),
                        )
                        .join(" · "),
                    })}
                  </p>
                )}
                {probe.decision && (
                  <p>
                    {t("logsExtras.sheet.scriptDecision", {
                      name: probe.decision.scriptName ?? "",
                      result: probe.decision.failed
                        ? t("logsExtras.sheet.decisionFailed")
                        : probe.decision.kind,
                      unapplied:
                        probe.decision.applied === false
                          ? t("logsExtras.sheet.decisionUnapplied")
                          : "",
                      reason: probe.decision.reason ?? "",
                    })}
                  </p>
                )}
              </section>
            )}
            {error && !group ? (
              <div className="rounded-lg border border-dashed p-6 text-center text-sm text-muted-foreground">
                {t("logsExtras.sheet.noBillingDetails")}
              </div>
            ) : null}

            {!group && !error ? (
              <div className="space-y-3">
                <Skeleton className="h-12 w-full" />
                <Skeleton className="h-40 w-full" />
              </div>
            ) : null}

            {group ? (
              <>
                <div className="flex flex-wrap items-center gap-2 rounded-lg border bg-muted/30 p-3 text-sm">
                  <span className="text-muted-foreground">{t("logsExtras.sheet.pricedSummary")}</span>
                  <span className="mono font-semibold">
                    {group.totals.length
                      ? group.totals.map((total) => money(total.amount, total.currency)).join(" · ")
                      : "—"}
                  </span>
                  <Badge variant="outline" className="ms-auto text-xs">
                    {t("logsExtras.sheet.unpricedBadge", { count: group.unpriced })}
                  </Badge>
                </div>

                <div className="space-y-3">
                  {group.items.map((attempt) => (
                    <AttemptCard
                      key={`${attempt.requestUid}-${attempt.attemptIndex}`}
                      item={attempt}
                    />
                  ))}
                </div>

                {page > 1 || group.hasNext ? (
                  <div className="flex items-center justify-end gap-2 pt-2">
                    <Button
                      variant="outline"
                      size="sm"
                      disabled={page === 1}
                      onClick={() => {
                        setPage(page - 1);
                      }}
                    >
                      <ChevronLeft className="size-4" />
                      {t("common.prevPage")}
                    </Button>
                    <span className="text-xs text-muted-foreground">
                      {t("common.pageNumber", { page })}
                    </span>
                    <Button
                      variant="outline"
                      size="sm"
                      disabled={!group.hasNext}
                      onClick={() => {
                        setPage(page + 1);
                      }}
                    >
                      {t("common.nextPage")}
                      <ChevronRight className="size-4" />
                    </Button>
                  </div>
                ) : null}
              </>
            ) : null}
          </div>
        </ScrollArea>
      </SheetContent>
    </Sheet>
  );
}
