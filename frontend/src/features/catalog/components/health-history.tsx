import { createContext, useContext, useEffect, useState } from "react";
import { Link } from "react-router";
import { useTranslation } from "react-i18next";
import { DropdownMenuItem } from "@/components/ui/dropdown-menu";
import { Ban, CheckCircle2, CirclePause, RotateCcw } from "lucide-react";
import { toast } from "sonner";
import { useAuth } from "@/context/auth-provider";
import { Button } from "@/components/ui/button";
import { Popover, PopoverContent, PopoverTrigger } from "@/components/ui/popover";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip";
import { CatalogStatusBadge } from "./catalog-cells";
import type { CatalogResource } from "../types";

type Bucket = { total: number; healthy: number; error: number; ms: number | null; models?: string[] };
type Circuit = {
  active: boolean; configured: boolean; suspendedAt?: string; scriptName?: string; reason?: string;
  current?: "healthy" | "degraded" | "error";
};
type History = {
  start: string;
  seconds: number;
  items: Record<string, { circuit?: Circuit; buckets: Record<number, Bucket> }>;
};
const rangeKeys = [
  [1, "catalogExtras.health.range1h"],
  [24, "catalogExtras.health.range24h"],
  [168, "catalogExtras.health.range7d"],
  [720, "catalogExtras.health.range30d"],
] as const;
const percent = (n: number, total: number) => total ? (100 * n / total).toFixed(2) + "%" : "—";
const delay = (ms: number) => ms >= 1000 ? (ms / 1000).toFixed(2) + "s" : `${Math.round(ms)}ms`;
const format = new Intl.DateTimeFormat(undefined, { month: "2-digit", day: "2-digit", hour: "2-digit", minute: "2-digit", hour12: false });

export type ReliabilityResource = CatalogResource | "mcp-servers" | "mcp-endpoints";

export function useHealthHistory(resource: ReliabilityResource, ids: string, revision?: number) {
  const [hours, setHours] = useState("24");
  const [serial, refresh] = useState(0);
  const [response, setResponse] = useState<{ key: string; data?: History }>();
  const enabled =
    resource === "providers" ||
    resource === "projects" ||
    resource === "mcp-servers" ||
    resource === "mcp-endpoints";
  const key = enabled && ids ? new URLSearchParams({ resource, hours, ids }).toString() : "";
  useEffect(() => {
    if (!key) return;
    const controller = new AbortController();
    let timer: number;
    async function load() {
      try {
        const res = await fetch("/api/v1/stats/reliability?" + key, { signal: controller.signal });
        if (!res.ok) throw new Error();
        const data = await res.json() as History;
        if (!controller.signal.aborted) setResponse({ key, data });
      } catch {
        if (!controller.signal.aborted) setResponse({ key });
      } finally {
        if (!controller.signal.aborted) timer = window.setTimeout(load, hours === "720" ? 60000 : 15000);
      }
    }
    void load();
    return () => { controller.abort(); window.clearTimeout(timer); };
  }, [key, hours, revision, serial]);
  return { resource, enabled, hours, setHours, reload: () => { refresh(n => n + 1); },
    data: response?.key === key ? response.data : undefined,
    failed: response?.key === key && !response.data };
}
export const HistoryContext = createContext<ReturnType<typeof useHealthHistory> | null>(null);
export function RangeSelect({ history }: { history: ReturnType<typeof useHealthHistory> }) {
  const { t } = useTranslation();
  if (!history.enabled) return null;
  return <Select value={history.hours} onValueChange={history.setHours}>
    <SelectTrigger size="sm" aria-label={t("catalogExtras.health.rangeAria")}><SelectValue /></SelectTrigger>
    <SelectContent>{rangeKeys.map(([h, key]) => <SelectItem key={h} value={String(h)}>{t("catalogExtras.health.recentRange", { label: t(key) })}</SelectItem>)}</SelectContent>
  </Select>;
}

function useCircuit(id: string) {
  const { t } = useTranslation();
  const history = useContext(HistoryContext);
  const circuit = history?.data?.items[id]?.circuit;
  const { csrfToken } = useAuth();
  async function resume() {
    if (!window.confirm(t("catalogExtras.health.resumeConfirm"))) return;
    const resumeUrl = id.startsWith("msv_")
      ? "/api/v1/health/mcp-servers/" + id + "/resume"
      : "/api/v1/health/providers/" + id + "/resume";
    try {
      const res = await fetch(resumeUrl, { method: "POST", headers: { "X-CSRF-Token": csrfToken } });
      if (!res.ok) throw new Error();
      history?.reload();
      toast.success(t("catalogExtras.health.resumedToast"));
    } catch { toast.error(t("catalogExtras.health.resumeFailedToast")); }
  }
  return { circuit, resume, failed: history?.failed };
}

export function AvailabilityAction({ item, busy, toggle, footer = false }: {
  item: { id: string; enabled: boolean }; busy: boolean; toggle: () => void; footer?: boolean;
}) {
  const { t } = useTranslation();
  const { circuit, resume } = useCircuit(item.id);
  const suspended = item.enabled && Boolean(circuit?.suspendedAt);
  const disable = item.enabled && !suspended;
  const disabled = busy || (item.enabled && item.id.startsWith("prv_") && !circuit);
  const onClick = suspended ? () => void resume() : toggle;
  const content = <>
    {disable ? <Ban className="size-4 text-amber-600 dark:text-amber-400" /> : <CheckCircle2 className="size-4 text-emerald-600 dark:text-emerald-400" />}
    <span>{t(disable ? "catalog.actions.disable" : "catalog.actions.enable")}</span>
  </>;
  return footer ? <Button type="button" variant="ghost" size="sm" className="h-7 gap-1.5 px-2 text-xs" disabled={disabled} onClick={onClick}>{content}</Button>
    : <DropdownMenuItem disabled={disabled} onClick={onClick}>{content}</DropdownMenuItem>;
}

export function CircuitBadge({ id, enabled }: { id: string; enabled: boolean }) {
  const { t } = useTranslation();
  const { circuit, resume, failed } = useCircuit(id);
  const supportsCircuit = id.startsWith("prv_") || id.startsWith("msv_");
  if (enabled && supportsCircuit && !circuit) return <span className="text-xs text-muted-foreground">{failed ? t("catalogExtras.health.statusUnknown") : "…"}</span>;
  if (!enabled || !circuit?.suspendedAt) return <CatalogStatusBadge enabled={enabled} />;
  const info = <div className="space-y-1 text-xs">
    <p className="font-medium">{circuit.scriptName || id} · {format.format(Date.parse(circuit.suspendedAt))}</p>
    <p className="break-words">{circuit.reason || t("catalogExtras.health.scriptPausedFallback")}</p>
    <p>{t("catalogExtras.health.probeRunningHint")}</p>
  </div>;
  return <Popover><Tooltip>
    <TooltipTrigger asChild><PopoverTrigger asChild>
      <button type="button" className="inline-flex items-center gap-1.5 rounded-full bg-orange-500/10 px-2 py-0.5 text-xs font-medium text-orange-700 dark:text-orange-300"><CirclePause className="size-3.5" />{t("catalogExtras.health.circuitOpen")}</button>
    </PopoverTrigger></TooltipTrigger>
    <TooltipContent className="max-w-64">{info}</TooltipContent>
  </Tooltip><PopoverContent className="space-y-3">{info}
    <Button size="sm" variant="outline" onClick={() => void resume()}><RotateCcw />{t("catalogExtras.health.manualResume")}</Button>
  </PopoverContent></Popover>;
}

function color(b: Bucket | undefined, provider: boolean) {
  if (!b?.total) return "bg-muted-foreground/20";
  const rate = b.healthy / b.total;
  const good = "bg-teal-600/80 dark:bg-teal-400/75";
  const warning = "bg-amber-500/80 dark:bg-amber-400/75";
  const bad = "bg-rose-500/80 dark:bg-rose-400/80";
  if (provider) return rate === 1 ? good : b.error * 2 >= b.total ? bad : warning;
  if (rate >= 0.99) return good;
  if (rate >= 0.95) return "bg-teal-500/50";
  if (rate >= 0.90) return warning;
  return rate >= 0.80 ? "bg-orange-500/75" : bad;
}

export function HealthBar({ id }: { id: string }) {
  const history = useContext(HistoryContext);
  const data = history?.data;
  const item = data?.items[id];
  const [index, setIndex] = useState(59);
  const { t } = useTranslation();
  const empty = t("catalog.columns.noSamples");
  if (!item) return <div className="min-w-48 text-xs text-muted-foreground">{history?.failed ? t("catalogExtras.health.statsUnavailable") : "…"}</div>;
  const { buckets, circuit } = item;
  const resource = history?.resource;
  const isMcpServer = resource === "mcp-servers";
  const isMcpEndpoint = resource === "mcp-endpoints";
  const isMcp = isMcpServer || isMcpEndpoint;
  const provider = !!circuit && !isMcp;
  const { n, ok, ms } = Object.values(buckets).reduce((acc, b) => ({ n: acc.n + b.total, ok: acc.ok + b.healthy, ms: acc.ms + (b.ms ?? 0) }), { n: 0, ok: 0, ms: 0 });
  const colors = Array.from({ length: 60 }, (_, i) => color(buckets[i], provider));
  const b = buckets[index];
  const start = Date.parse(data.start) + data.seconds * index * 1000;
  const end = start + data.seconds * 1000;
  const windowLabel = format.format(start) + " – " + format.format(end);
  const linkTo = (() => {
    if (isMcp) {
      const p = new URLSearchParams({ start: new Date(start).toISOString(), end: new Date(end).toISOString() });
      p.set(isMcpServer ? "server" : "endpoint", id);
      if (isMcpServer) p.set("protocol", "1");
      return "/mcp-logs?" + p.toString();
    }
    const p = new URLSearchParams({ project: provider ? "system" : id, start: new Date(start).toISOString(), end: new Date(end).toISOString() });
    if (provider) p.set("provider", id);
    return "/model-logs?" + p.toString();
  })();
  const current = circuit ? (!circuit.configured ? t("catalogExtras.health.unmonitored") : !circuit.active ? t("catalogExtras.health.paused") : circuit.current ? t(`catalogExtras.health.${circuit.current}`) : empty) : empty;
  const summaryLabel = provider
    ? current + (n ? " · " + delay(ms / n) : "")
    : n
      ? t("catalogExtras.health.requestsCount", { count: n.toLocaleString() as unknown as number }) + (isMcpServer && ms > 0 ? " · " + delay(ms / n) : "")
      : isMcpServer && circuit && !circuit.active
        ? t("catalogExtras.health.paused")
        : empty;
  const modelsPreview = b?.models?.length
    ? b.models.slice(0, 4).join(" · ") + (b.models.length > 4 ? ` +${b.models.length - 4}` : "")
    : null;
  const hasDegraded = provider || isMcpServer;
  return <div className="min-w-52 space-y-1.5 py-0.5 text-xs tabular-nums">
    <div className="flex items-center justify-between gap-4 text-muted-foreground">
      <span>{summaryLabel}</span>
      <span className="font-medium text-foreground">{percent(ok, n)}</span>
    </div>
    <Tooltip><TooltipTrigger asChild>
      <Link to={linkTo} aria-label={t("catalogExtras.health.viewLogsAria", { window: windowLabel })}
        className="flex h-3 w-full overflow-hidden rounded-sm focus-visible:ring-2 focus-visible:ring-ring" onPointerDown={e => {
          const rect = e.currentTarget.getBoundingClientRect();
          setIndex(Math.max(0, Math.min(59, Math.floor((e.clientX - rect.left) * 60 / rect.width))));
        }} onKeyDown={e => {
          if (e.key === "ArrowLeft" || e.key === "ArrowRight") { e.preventDefault(); setIndex(i => Math.max(0, Math.min(59, i + (e.key === "ArrowLeft" ? -1 : 1)))); }
        }}>
        {colors.map((tone, i) => (
          <span key={i} onPointerEnter={() => { setIndex(i); }} className="group flex h-full flex-1">
            <span className={"w-full transition-[filter] group-hover:brightness-110 " + tone} />
          </span>
        ))}
      </Link>
    </TooltipTrigger><TooltipContent sideOffset={5} className="max-w-72 space-y-1 p-3 tabular-nums">
      <p>{windowLabel}</p>
      {b?.total ? <>
        {modelsPreview ? <p>{modelsPreview}</p> : null}
        <p>{provider ? t("catalogExtras.health.checksLabel") : t("catalogExtras.health.requestsLabel")} {b.total} · {provider ? t("catalogExtras.health.healthyRate") : t("catalogExtras.health.successRate")} {percent(b.healthy, b.total)}</p>
        <p>{hasDegraded ? t("catalogExtras.health.normalLabel") : t("catalogExtras.health.successLabel")} {b.healthy} {hasDegraded ? t("catalogExtras.health.degradedCount", { count: b.total - b.healthy - b.error }) : null} · {t("catalogExtras.health.errorCount", { count: b.error })}</p>
        {(hasDegraded || (isMcpEndpoint && b.ms != null && b.ms > 0)) ? <p>{t("catalogExtras.health.availability", { rate: percent(b.total - b.error, b.total), latency: delay((b.ms ?? 0) / b.total) })}</p> : null}
      </> : <p>{empty}</p>}
    </TooltipContent></Tooltip>
  </div>;
}
