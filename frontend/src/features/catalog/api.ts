import { i18n } from "@/i18n";
import { transportRpc } from "@/lib/transport";
import { WsRpcError } from "@/lib/ws-client";
import type {
  CatalogBatchAction,
  CatalogDetails,
  CatalogPageData,
  CatalogResource,
  CatalogStatus,
  IconCatalogResponse,
  RouteSimulationResult,
  ScriptItem,
  ScriptScope,
  ValidateScriptsResult,
} from "./types";

export class CatalogError extends Error {
  constructor(
    readonly status: number,
    readonly code?: string,
    readonly detail?: string,
  ) {
    super(detail ? `${code ?? "error"}: ${detail}` : `Catalog request failed: HTTP ${status}`);
  }
}

async function requestJson<T>(path: string, init: RequestInit): Promise<T> {
  const response = await fetch(`/api/v1/catalog/${path}`, {
    ...init,
    credentials: "same-origin",
  });
  const body: unknown = await response.json().catch(() => null);
  if (!response.ok) {
    const code =
      typeof body === "object" && body !== null && "error" in body && typeof body.error === "string"
        ? body.error
        : undefined;
    const message =
      typeof body === "object" && body !== null && "message" in body && typeof body.message === "string"
        ? body.message
        : undefined;
    throw new CatalogError(response.status, code, message);
  }
  return body as T;
}

function searchToParams(search: string): Record<string, unknown> {
  const params = new URLSearchParams(search);
  const result: Record<string, unknown> = {};
  for (const [key, val] of params.entries()) {
    if (key === "page" || key === "page_size" || key === "expected_revision") {
      const n = Number(val);
      if (!Number.isNaN(n)) result[key] = n;
    } else if (key === "enabled") {
      if (val === "true") result[key] = true;
      else if (val === "false") result[key] = false;
    } else {
      result[key] = val;
    }
  }
  return result;
}

async function catalogTransport<T>(
  options: Parameters<typeof transportRpc<T>>[0],
): Promise<T> {
  try {
    return await transportRpc<T>(options);
  } catch (err) {
    if (err instanceof WsRpcError) {
      throw new CatalogError(err.status, err.code, err.detail);
    }
    throw err;
  }
}

export function listCatalog<T extends CatalogResource>(
  resource: T,
  search: string,
  signal: AbortSignal,
) {
  return catalogTransport<CatalogPageData<T>>({
    method: "catalog.list",
    params: { resource, ...searchToParams(search) },
    signal,
    httpFallback: (sig) => requestJson<CatalogPageData<T>>(`${resource}?${search}`, { signal: sig }),
  });
}

export function getCatalogDetails<T extends CatalogResource>(
  resource: T,
  search: string,
  signal: AbortSignal,
) {
  return catalogTransport<CatalogDetails<T>>({
    method: "catalog.detail",
    params: { resource, ...searchToParams(search) },
    signal,
    httpFallback: (sig) =>
      requestJson<CatalogDetails<T>>(`${resource}/detail?${search}`, { signal: sig }),
  });
}

export function getCatalogStatus(signal: AbortSignal) {
  return catalogTransport<CatalogStatus>({
    method: "catalog.status",
    signal,
    httpFallback: (sig) => requestJson<CatalogStatus>("status", { signal: sig }),
  });
}

const ICON_CATALOG_STORAGE_KEY = "linguist:catalog-icons:v2";
const ICON_CATALOG_TTL_MS = 24 * 60 * 60 * 1000;

interface StoredIconCatalog {
  savedAt: number;
  data: IconCatalogResponse;
}

let cachedIconCatalog: IconCatalogResponse | null = null;
let cachedIconCatalogSavedAt = 0;
let inflightIconCatalog: Promise<IconCatalogResponse> | null = null;

function readStoredIconCatalog(): StoredIconCatalog | null {
  if (typeof window === "undefined") return null;
  try {
    const raw = window.localStorage.getItem(ICON_CATALOG_STORAGE_KEY);
    if (!raw) return null;
    const parsed: unknown = JSON.parse(raw);
    if (
      typeof parsed === "object" &&
      parsed !== null &&
      "savedAt" in parsed &&
      typeof parsed.savedAt === "number" &&
      "data" in parsed &&
      typeof parsed.data === "object" &&
      parsed.data !== null &&
      "packs" in parsed.data &&
      Array.isArray(parsed.data.packs) &&
      parsed.data.packs.length > 0
    ) {
      return parsed as StoredIconCatalog;
    }
  } catch {
    // Ignore corrupt or blocked localStorage entries.
  }
  return null;
}

function writeStoredIconCatalog(data: IconCatalogResponse, savedAt: number): void {
  if (typeof window === "undefined") return;
  try {
    const payload: StoredIconCatalog = { savedAt, data };
    window.localStorage.setItem(ICON_CATALOG_STORAGE_KEY, JSON.stringify(payload));
  } catch {
    // Ignore quota or privacy mode errors.
  }
}

export function getCachedCatalogIcons(): IconCatalogResponse | null {
  if (cachedIconCatalog) {
    return cachedIconCatalog;
  }
  const stored = readStoredIconCatalog();
  if (!stored) return null;
  cachedIconCatalog = stored.data;
  cachedIconCatalogSavedAt = stored.savedAt;
  return cachedIconCatalog;
}

function isIconCatalogCacheFresh(): boolean {
  return cachedIconCatalog !== null && Date.now() - cachedIconCatalogSavedAt < ICON_CATALOG_TTL_MS;
}

function fetchIconCatalogShared(): Promise<IconCatalogResponse> {
  if (!inflightIconCatalog) {
    inflightIconCatalog = catalogTransport<IconCatalogResponse>({
      method: "catalog.icons",
      httpFallback: (sig) => requestJson<IconCatalogResponse>("icons", { signal: sig }),
    })
      .then((res) => {
        const now = Date.now();
        cachedIconCatalog = res;
        cachedIconCatalogSavedAt = now;
        writeStoredIconCatalog(res, now);
        return res;
      })
      .finally(() => {
        inflightIconCatalog = null;
      });
  }
  return inflightIconCatalog;
}

export async function listCatalogIcons(options?: {
  forceRefresh?: boolean;
}): Promise<IconCatalogResponse> {
  const existing = getCachedCatalogIcons();
  if (!options?.forceRefresh && existing) {
    if (!isIconCatalogCacheFresh()) {
      void fetchIconCatalogShared().catch(() => {
        // Keep stale cached catalog if background revalidation fails.
      });
    }
    return existing;
  }
  return fetchIconCatalogShared();
}

export function prefetchCatalogIcons(): void {
  const existing = getCachedCatalogIcons();
  if (existing && isIconCatalogCacheFresh()) return;
  void fetchIconCatalogShared().catch(() => {
    // Best-effort warmup; picker retries on demand.
  });
}

export function createCatalogItem(
  resource: CatalogResource,
  payload: Record<string, unknown>,
  csrfToken: string,
) {
  return catalogTransport<{ ok: boolean; revision: number; id: string }>({
    method: "catalog.create",
    params: { resource, payload },
    csrfToken,
    isMutation: true,
    httpFallback: () =>
      requestJson<{ ok: boolean; revision: number; id: string }>(resource, {
        method: "POST",
        headers: {
          "Content-Type": "application/json",
          "X-CSRF-Token": csrfToken,
        },
        body: JSON.stringify(payload),
      }),
  });
}

export function updateCatalogItem(
  resource: CatalogResource,
  payload: Record<string, unknown>,
  csrfToken: string,
) {
  return catalogTransport<{ ok: boolean; revision: number }>({
    method: "catalog.update",
    params: { resource, payload },
    csrfToken,
    isMutation: true,
    httpFallback: () =>
      requestJson<{ ok: boolean; revision: number }>(resource, {
        method: "PUT",
        headers: {
          "Content-Type": "application/json",
          "X-CSRF-Token": csrfToken,
        },
        body: JSON.stringify(payload),
      }),
  });
}

export function deleteCatalogItem(
  resource: CatalogResource,
  query: string,
  csrfToken: string,
) {
  return catalogTransport<{ ok: boolean; revision: number }>({
    method: "catalog.delete",
    params: { resource, ...searchToParams(query) },
    csrfToken,
    isMutation: true,
    httpFallback: () =>
      requestJson<{ ok: boolean; revision: number }>(`${resource}?${query}`, {
        method: "DELETE",
        headers: {
          "X-CSRF-Token": csrfToken,
        },
      }),
  });
}

export function reorderCatalogItems(
  resource: CatalogResource,
  payload: { parentId?: string; orderedIds: string[]; expectedRevision?: number },
  csrfToken: string,
) {
  return catalogTransport<{ ok: boolean; revision: number }>({
    method: "catalog.reorder",
    params: { resource, ...payload },
    csrfToken,
    isMutation: true,
    httpFallback: () =>
      requestJson<{ ok: boolean; revision: number }>(`${resource}/reorder`, {
        method: "POST",
        headers: {
          "Content-Type": "application/json",
          "X-CSRF-Token": csrfToken,
        },
        body: JSON.stringify(payload),
      }),
  });
}

export function batchCatalogItems(
  resource: CatalogResource,
  payload: { ids: string[]; action: CatalogBatchAction; expectedRevision?: number },
  csrfToken: string,
) {
  return catalogTransport<{ ok: boolean; revision: number; affectedCount?: number }>({
    method: "catalog.batch",
    params: { resource, ...payload },
    csrfToken,
    isMutation: true,
    httpFallback: () =>
      requestJson<{ ok: boolean; revision: number; affectedCount?: number }>(`${resource}/batch`, {
        method: "POST",
        headers: {
          "Content-Type": "application/json",
          "X-CSRF-Token": csrfToken,
        },
        body: JSON.stringify(payload),
      }),
  });
}

export function simulateRoute(
  payload: {
    projectId: string;
    callModelId: string;
    modelType?: string;
    body: Record<string, unknown>;
    headers?: Record<string, string>;
  },
  csrfToken: string,
) {
  return catalogTransport<RouteSimulationResult>({
    method: "catalog.routes.simulate",
    params: payload,
    csrfToken,
    isMutation: true,
    httpFallback: () =>
      requestJson<RouteSimulationResult>("routes/simulate", {
        method: "POST",
        headers: {
          "Content-Type": "application/json",
          "X-CSRF-Token": csrfToken,
        },
        body: JSON.stringify(payload),
      }),
  });
}

export function validateScripts(
  scripts: ScriptItem[],
  scope: ScriptScope,
  csrfToken: string,
) {
  return catalogTransport<ValidateScriptsResult>({
    method: "catalog.scripts.validate",
    params: { scripts, scope },
    csrfToken,
    isMutation: true,
    httpFallback: () =>
      requestJson<ValidateScriptsResult>("scripts/validate", {
        method: "POST",
        headers: {
          "Content-Type": "application/json",
          "X-CSRF-Token": csrfToken,
        },
        body: JSON.stringify({ scripts, scope }),
      }),
  });
}

export function catalogErrorMessage(error: unknown) {
  if (error instanceof CatalogError) {
    if (error.detail) return error.detail;
    if (error.code === "revision_conflict") return i18n.t("catalogExtras.errors.revisionConflict");
    if (error.code === "has_children") return i18n.t("catalogExtras.errors.hasChildren");
    if (error.code === "csrf_mismatch") return i18n.t("catalogExtras.errors.csrfMismatch");
    if (error.code === "catalog_disabled") return i18n.t("catalogExtras.errors.catalogDisabled");
    if (error.status === 401) return i18n.t("catalogExtras.errors.unauthorized");
    if (error.status === 404) return i18n.t("catalogExtras.errors.notFound");
    if (error.status === 503) return i18n.t("catalogExtras.errors.pgUnavailable");
    if (error.status === 400) return i18n.t("catalogExtras.errors.badRequest");
  }
  return i18n.t("catalogExtras.errors.defaultFailed");
}
