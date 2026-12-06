import { transportRpc } from "@/lib/transport";
import { WsRpcError } from "@/lib/ws-client";
import type {
  CatalogDetails,
  CatalogPageData,
  CatalogResource,
  CatalogStatus,
  DryRunResult,
  GlobalScriptItem,
  GlobalScriptsPageData,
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
    } else if (key === "include_deleted") {
      result[key] = val === "true";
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

export function listGlobalScripts(search: string, signal: AbortSignal) {
  return catalogTransport<GlobalScriptsPageData>({
    method: "catalog.list",
    params: { resource: "scripts", ...searchToParams(search) },
    signal,
    httpFallback: (sig) => requestJson<GlobalScriptsPageData>(`scripts?${search}`, { signal: sig }),
  });
}

export function getGlobalScriptDetail(id: string, signal: AbortSignal) {
  return catalogTransport<{ revision: number; item: GlobalScriptItem }>({
    method: "catalog.detail",
    params: { resource: "scripts", id },
    signal,
    httpFallback: (sig) =>
      requestJson<{ revision: number; item: GlobalScriptItem }>(
        `scripts/detail?id=${encodeURIComponent(id)}`,
        { signal: sig },
      ),
  });
}

export function getCatalogStatus(signal: AbortSignal) {
  return catalogTransport<CatalogStatus>({
    method: "catalog.status",
    signal,
    httpFallback: (sig) => requestJson<CatalogStatus>("status", { signal: sig }),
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

export function dryRunCatalog(
  payload: { projectId: string; model: string; stream: boolean },
  csrfToken: string,
) {
  return catalogTransport<DryRunResult>({
    method: "catalog.dryRun",
    params: payload,
    csrfToken,
    isMutation: true,
    httpFallback: () =>
      requestJson<DryRunResult>("dry-run", {
        method: "POST",
        headers: {
          "Content-Type": "application/json",
          "X-CSRF-Token": csrfToken,
        },
        body: JSON.stringify(payload),
      }),
  });
}

export function catalogErrorMessage(error: unknown) {
  if (error instanceof CatalogError) {
    if (error.detail) return error.detail;
    if (error.code === "revision_conflict") return "配置已被其他会话修改，请刷新后重试";
    if (error.code === "has_children") return "请先删除下属子模型后再删除该项";
    if (error.code === "csrf_mismatch") return "CSRF 校验失败，请刷新页面";
    if (error.code === "catalog_disabled") return "目录服务不可用";
    if (error.status === 401) return "登录已失效，请重新登录";
    if (error.status === 404) return "配置项不存在";
    if (error.status === 503) return "PostgreSQL 暂不可用";
    if (error.status === 400) return "请求参数或脚本无效";
  }
  return "操作失败";
}
