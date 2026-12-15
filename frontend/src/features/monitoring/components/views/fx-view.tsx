import { useCallback, useEffect, useState } from "react";
import { ArrowLeftRight, CalendarClock, TrendingUp, X } from "lucide-react";
import { useTranslation } from "react-i18next";
import { usePreferences } from "@/context/preferences-provider";
import { useRealtime } from "@/context/realtime-provider";
import { formatLocalDate } from "@/lib/date-range";
import { Button } from "@/components/ui/button";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import type { MonitoringQueryParams } from "../../api";
import { normalizeFxComparison } from "../../fx-comparison";
import { useMonitoringColors, type MonitoringColorToken } from "../../palette";
import { ChartCard } from "../chart-card";
import { LineAreaChart } from "../charts/line-area-chart";
import { StatKpiCard } from "../stat-kpi-card";

interface FxPoint {
  date: string;
  rate: string | null;
  baseDate: string | null;
  quoteDate: string | null;
}

interface FxResponse {
  base: string;
  quote: string;
  source: string;
  updatedAt: string | null;
  missingDays: number;
  points: FxPoint[];
}

const CURRENCIES = ["USD", "CNY", "EUR", "GBP", "JPY", "HKD", "SGD", "KRW", "CAD", "AUD", "CHF"];
const RANGE_DAYS = { "1h": 1, "6h": 1, "24h": 1, "7d": 7, "30d": 30, "90d": 90 } as const;

export function FxView({ queryParams }: { queryParams: MonitoringQueryParams }) {
  const { t } = useTranslation();
  const { preferences } = usePreferences();
  const { onEvent } = useRealtime();
  const colors = useMonitoringColors();
  const [base, setBase] = useState("USD");
  const [quote, setQuote] = useState(preferences.displayCurrency || "CNY");
  const [result, setResult] = useState<{ key: string; data: FxResponse } | null>(null);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState(false);
  const [reload, setReload] = useState(0);
  const refresh = useCallback(() => { setReload((value) => value + 1); }, []);
  const now = new Date();
  const from = formatLocalDate(queryParams.startTime ? new Date(queryParams.startTime) : new Date(now.getTime() - RANGE_DAYS[queryParams.range] * 86_400_000));
  const to = formatLocalDate(queryParams.endTime ? new Date(new Date(queryParams.endTime).getTime() - 1) : now);
  const requestKey = `${base}:${quote}:${from}:${to}`;
  const data = result?.key === requestKey ? result.data : null;

  useEffect(() => onEvent("billing.fx_updated", refresh), [onEvent, refresh]);
  useEffect(() => {
    const controller = new AbortController();
    setLoading(true);
    setError(false);
    const qs = new URLSearchParams({ base, quote, from, to });
    void fetch(`/api/v1/billing/fx/history?${qs}`, { credentials: "same-origin", signal: controller.signal })
      .then(async (response) => {
        if (!response.ok) throw new Error("FX history unavailable");
        return response.json() as Promise<FxResponse>;
      })
      .then((response) => { if (!controller.signal.aborted) setResult({ key: requestKey, data: response }); })
      .catch(() => { if (!controller.signal.aborted) setError(true); })
      .finally(() => { if (!controller.signal.aborted) setLoading(false); });
    return () => { controller.abort(); };
  }, [base, quote, from, to, reload, requestKey]);

  useEffect(() => {
    if (!data?.missingDays || loading) return;
    const timer = window.setTimeout(refresh, 15_000);
    return () => { window.clearTimeout(timer); };
  }, [data, loading, refresh]);

  const allPoints = data?.points ?? [];
  const points = allPoints.filter((point) => point.rate !== null && Number.isFinite(Number(point.rate)));
  const first = points[0];
  const last = points.at(-1);
  const change = first && last && Number(first.rate) !== 0 ? ((Number(last.rate) / Number(first.rate)) - 1) * 100 : null;
  const options = [...new Set([...CURRENCIES, base, quote])];
  const select = (value: string, onChange: (next: string) => void, label: string) => (
    <Select value={value} onValueChange={onChange}>
      <SelectTrigger aria-label={label} className="w-28"><SelectValue /></SelectTrigger>
      <SelectContent>{options.map((currency) => <SelectItem key={currency} value={currency}>{currency}</SelectItem>)}</SelectContent>
    </Select>
  );

  return (
    <div className="space-y-6">
      <div className="flex flex-wrap items-center gap-2">
        {select(base, setBase, t("monitoring.fx.base"))}
        <Button type="button" variant="ghost" size="icon" aria-label={t("monitoring.fx.swap")} onClick={() => { setBase(quote); setQuote(base); }}><ArrowLeftRight className="size-4" /></Button>
        {select(quote, setQuote, t("monitoring.fx.quote"))}
        <span className="text-xs text-muted-foreground">{t("monitoring.fx.pair", { base, quote })}</span>
      </div>
      {error ? <div role="alert" className="flex items-center gap-2 text-sm text-destructive">{t("monitoring.fx.loadFailed")} <Button type="button" size="sm" variant="outline" onClick={refresh}>{t("catalogExtras.iconPicker.retry")}</Button></div> : null}
      <div className="grid grid-cols-1 gap-4 sm:grid-cols-3">
        <StatKpiCard loading={loading && !data} title={t("monitoring.fx.latest")} value={last ? Number(last.rate).toFixed(6) : "—"} subValue={last ? `${last.date} · ${last.baseDate} / ${last.quoteDate}` : "—"} icon={<ArrowLeftRight className="size-4" />} />
        <StatKpiCard loading={loading && !data} title={t("monitoring.fx.change")} value={change === null ? "—" : `${change >= 0 ? "+" : ""}${change.toFixed(2)}%`} subValue={first && last ? `${first.date} → ${last.date}` : "—"} icon={<TrendingUp className="size-4" />} />
        <StatKpiCard loading={loading && !data} title={t("monitoring.fx.source")} value="Frankfurter" subValue={data?.updatedAt ? new Date(data.updatedAt).toLocaleString() : t("monitoring.fx.pending")} icon={<CalendarClock className="size-4" />} />
      </div>
      <ChartCard fullWidth title={t("monitoring.fx.chart")} description={t("monitoring.fx.description")} loading={loading && !data} empty={points.length === 0} emptyText={t("monitoring.fx.pending")}>
        <LineAreaChart data={allPoints.map((point) => {
          const values: Record<string, number> = {};
          if (point.rate !== null) values.rate = Number(point.rate);
          return { label: point.date, values };
        })} series={[{ key: "rate", label: `${base} / ${quote}`, color: colors.token("blue") }]} formatValue={(value) => value.toFixed(6)} />
      </ChartCard>
      {data && data.missingDays > 0 ? <p className="text-xs text-amber-600 dark:text-amber-400">{t("monitoring.fx.missing", { count: data.missingDays })}</p> : null}
      <FxComparison base={base} quote={quote} from={from} to={to} primary={data} primaryLoading={loading} reload={reload} refresh={refresh} options={options} />
    </div>
  );
}

const COMPARISON_COLORS: MonitoringColorToken[] = ["blue", "teal", "indigo", "amber", "rose"];

function FxComparison({ base, quote, from, to, primary, primaryLoading, reload, refresh, options }: {
  base: string;
  quote: string;
  from: string;
  to: string;
  primary: FxResponse | null;
  primaryLoading: boolean;
  reload: number;
  refresh: () => void;
  options: string[];
}) {
  const { t } = useTranslation();
  const colors = useMonitoringColors();
  const [selected, setSelected] = useState(["EUR", "JPY"]);
  const [result, setResult] = useState<{ key: string; data: FxResponse[]; failed: string[] } | null>(null);
  const [loading, setLoading] = useState(false);
  const quotes = selected.filter((item) => item !== base && item !== quote);
  const quoteKey = quotes.join(",");
  const requestKey = `${base}:${from}:${to}:${quoteKey}`;
  const comparison = result?.key === requestKey ? result : null;
  const available = options.filter((item) => item !== base && item !== quote && !quotes.includes(item));

  useEffect(() => {
    const controller = new AbortController();
    const requestedQuotes = quoteKey ? quoteKey.split(",") : [];
    if (requestedQuotes.length === 0) return () => { controller.abort(); };
    setLoading(true);
    void Promise.allSettled(requestedQuotes.map(async (target) => {
      const qs = new URLSearchParams({ base, quote: target, from, to });
      const response = await fetch(`/api/v1/billing/fx/history?${qs}`, { credentials: "same-origin", signal: controller.signal });
      if (!response.ok) throw new Error("FX history unavailable");
      return response.json() as Promise<FxResponse>;
    })).then((responses) => {
      if (controller.signal.aborted) return;
      const data: FxResponse[] = [];
      const failed: string[] = [];
      responses.forEach((response, index) => {
        if (response.status === "fulfilled") data.push(response.value);
        else if (requestedQuotes[index]) failed.push(requestedQuotes[index]);
      });
      setResult({ key: requestKey, data, failed });
      setLoading(false);
    });
    return () => { controller.abort(); };
  }, [base, from, to, quoteKey, requestKey, reload]);

  useEffect(() => {
    if (!comparison?.data.some((item) => item.missingDays > 0) || loading) return;
    const timer = window.setTimeout(refresh, 15_000);
    return () => { window.clearTimeout(timer); };
  }, [comparison, loading, refresh]);

  const responses = [...(primary ? [primary] : []), ...(comparison?.data ?? [])];
  const normalized = normalizeFxComparison(from, responses.map((item) => ({ key: item.quote, points: item.points })));
  const chartSeries = responses.filter((item) => !normalized.unavailable.includes(item.quote)).map((item) => ({
    key: item.quote,
    label: `${base} / ${item.quote}`,
    color: colors.token(COMPARISON_COLORS[[quote, ...quotes].indexOf(item.quote)] ?? "blue"),
  }));
  const missing = responses.filter((item) => item.missingDays > 0).map((item) => item.quote);
  return (
    <div className="space-y-3">
      <div className="flex flex-wrap items-center gap-2">
        <span className="text-sm font-medium">{t("monitoring.fx.comparePairs")}</span>
        {quotes.map((item) => (
          <Button key={item} type="button" size="sm" variant="outline" aria-label={t("monitoring.fx.removeComparison", { currency: item })} onClick={() => { setSelected((previous) => previous.filter((value) => value !== item)); }}>
            {base} / {item}<X className="size-3" aria-hidden="true" />
          </Button>
        ))}
        {quotes.length < 4 && available.length > 0 ? (
          <Select value="" onValueChange={(item) => { setSelected((previous) => [...previous.filter((value) => value !== base && value !== quote), item]); }}>
            <SelectTrigger aria-label={t("monitoring.fx.addComparison")} className="w-40"><SelectValue placeholder={t("monitoring.fx.addComparison")} /></SelectTrigger>
            <SelectContent>{available.map((item) => <SelectItem key={item} value={item}>{item}</SelectItem>)}</SelectContent>
          </Select>
        ) : null}
      </div>
      {comparison?.failed.length ? <div role="alert" className="flex flex-wrap items-center gap-2 text-sm text-destructive">{t("monitoring.fx.comparisonLoadFailed", { pairs: comparison.failed.join(", ") })}<Button type="button" size="sm" variant="outline" onClick={refresh}>{t("common.retry")}</Button></div> : null}
      <ChartCard fullWidth title={t("monitoring.fx.comparisonChart")} description={t("monitoring.fx.comparisonDescription")} loading={(primaryLoading && !primary) || (quotes.length > 0 && loading && !comparison)} empty={chartSeries.length === 0} emptyText={t("monitoring.fx.pending")}>
        <LineAreaChart key={chartSeries.map((item) => item.key).join(",")} data={normalized.points} series={chartSeries} formatValue={(value) => value.toFixed(2)} yDomain={["auto", "auto"]} referenceLines={[{ y: 100 }]} />
      </ChartCard>
      {normalized.unavailable.length ? <p role="status" className="text-xs text-amber-600 dark:text-amber-400">{t("monitoring.fx.comparisonNoBaseline", { pairs: normalized.unavailable.join(", "), date: from })}</p> : null}
      {missing.length ? <p role="status" className="text-xs text-amber-600 dark:text-amber-400">{t("monitoring.fx.comparisonMissing", { pairs: missing.join(", ") })}</p> : null}
    </div>
  );
}
