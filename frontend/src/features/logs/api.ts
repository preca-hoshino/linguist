import { i18n } from "@/i18n";
import { transportRpc } from "@/lib/transport";
import { WsRpcError } from "@/lib/ws-client";

export interface BillingAttempt {
  requestUid: string;
  parentRequestUid: string | null;
  attemptIndex: number;
  createdAt: string;
  projectName: string;
  providerName: string;
  modelName: string;
  modelId: string;
  statusCode: number;
  currency: string | null;
  amount: string | null;
  convertedAmount: string | null;
  billingStatus: string | null;
  details: Record<string, unknown> | null;
}

export interface BillingAttemptGroup {
  requestUid: string;
  items: BillingAttempt[];
  totals: { currency: string; amount: string; count: number }[];
  unpriced: number;
  hasNext: boolean;
}

export interface BillingAmount {
  currency: string;
  amount: string;
}

export interface BillingDashboard {
  today: string;
  totals: BillingAmount[];
  unpriced: number;
  days: { date: string; totals: BillingAmount[]; unpriced: number; wallAmount: string | null }[];
  items: { requestUid: string; currency: string | null; amount: string | null; convertedAmount: string | null; billingStatus: string | null }[];
  displayCurrency: string | null;
  convertedTotal: string | null;
  wallCurrency: string | null;
  wallApproximate: boolean;
}

export class BillingError extends Error {
  constructor(readonly status: number, readonly code: string) {
    super(code);
  }
}

async function request<T>(path: string, signal: AbortSignal, init?: RequestInit): Promise<T> {
  const response = await fetch(`/api/v1/billing/${path}`, {
    ...init,
    credentials: "same-origin",
    signal,
  });
  if (!response.ok) {
    const body: unknown = await response.json().catch(() => null);
    const code = typeof body === "object" && body !== null && "error" in body && typeof body.error === "string" ? body.error : "billing_unavailable";
    throw new BillingError(response.status, code);
  }
  return await response.json() as T;
}

export function getReferenceRate(currency: string, signal: AbortSignal) {
  return transportRpc<{ target: string | null; rate: string | null; date: string | null }>({
    method: "billing.fx",
    params: { currency },
    signal,
    httpFallback: (sig) =>
      request<{ target: string | null; rate: string | null; date: string | null }>(
        `fx?${new URLSearchParams({ currency })}`,
        sig ?? signal,
      ),
  }).catch((err: unknown) => {
    if (err instanceof WsRpcError) throw new BillingError(err.status, err.code);
    throw err;
  });
}

export function getBillingAttempts(requestUid: string, page: number, signal: AbortSignal) {
  const query = new URLSearchParams({ request_uid: requestUid, page: String(page) });
  return transportRpc<BillingAttemptGroup>({
    method: "billing.attempts",
    params: { requestUid, page },
    signal,
    httpFallback: (sig) => statsRequest<BillingAttemptGroup>(`attempts?${query}`, sig ?? signal),
  }).catch((err: unknown) => {
    if (err instanceof WsRpcError) throw new BillingError(err.status, err.code);
    throw err;
  });
}

export function getBillingDashboard(
  projectId: string,
  providerId: string,
  requestUids: string[],
  signal: AbortSignal,
  displayCurrency?: string,
) {
  const currency = displayCurrency?.trim() || undefined;
  return transportRpc<BillingDashboard>({
    method: "billing.dashboard",
    params: {
      projectId: projectId || null,
      providerId: providerId || null,
      ...(currency ? { displayCurrency: currency } : {}),
      requestUids,
    },
    signal,
    httpFallback: (sig) =>
      statsRequest<BillingDashboard>("", sig ?? signal, {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({
          projectId: projectId || null,
          providerId: providerId || null,
          ...(currency ? { displayCurrency: currency } : {}),
          requestUids,
        }),
      }),
  }).catch((err: unknown) => {
    if (err instanceof WsRpcError) throw new BillingError(err.status, err.code);
    throw err;
  });
}

async function statsRequest<T>(path: string, signal: AbortSignal, init?: RequestInit): Promise<T> {
  const response = await fetch(`/api/v1/stats/billing${path ? `/${path}` : ""}`, {
    ...init,
    credentials: "same-origin",
    signal,
  });
  if (!response.ok) throw new Error("billing_unavailable");
  return await response.json() as T;
}

export function billingStatus(status: string | null): string {
  const key = status ?? "";
  const known = [
    "priced",
    "unpriced",
    "script_error",
    "estimated",
    "missing_price",
    "missing_usage",
    "invalid_usage",
    "unsupported_price",
    "target_changed",
    "pricing_error",
    "invalid_price",
  ];
  return known.includes(key)
    ? i18n.t(`logsExtras.billingStatuses.${key}` as never)
    : i18n.t("logsExtras.billingStatuses.unrecorded");
}

export function money(amount: string | null, currency: string | null): string {
  if (amount === null || currency === null) return "—";
  return `${currency} ${amount.replace(/(\.\d*?)0+$/, "$1").replace(/\.$/, "")}`;
}

export function billingError(error: unknown): string {
  const code = error instanceof Error ? error.message : "billing_unavailable";
  const known = [
    "unauthorized",
    "catalog_disabled",
    "invalid_price",
    "model_not_found",
    "invalid_query",
  ];
  return known.includes(code)
    ? i18n.t(`logsExtras.billingErrors.${code}` as never)
    : i18n.t("logsExtras.billingErrors.defaultFailed");
}
