import { transportRpc } from "@/lib/transport";
import { WsRpcError } from "@/lib/ws-client";
import { CatalogError } from "@/features/catalog/api";
import type {
  EntityPickerOption,
  InspectorBaseRequest,
  InspectorEventRequest,
  InspectorExecutionResult,
} from "./types";

async function requestInspectorJson<T>(path: string, init: RequestInit): Promise<T> {
  const response = await fetch(`/api/v1/catalog/scripts/inspector/${path}`, {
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
      typeof body === "object" &&
      body !== null &&
      "message" in body &&
      typeof body.message === "string"
        ? body.message
        : undefined;
    throw new CatalogError(response.status, code, message);
  }
  return body as T;
}

async function inspectorTransport<T>(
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

export function inspectorInit(
  payload: InspectorBaseRequest,
  csrfToken: string,
  signal?: AbortSignal,
): Promise<InspectorExecutionResult> {
  return inspectorTransport<InspectorExecutionResult>({
    method: "catalog.scripts.inspector.init",
    params: payload as unknown as Record<string, unknown>,
    csrfToken,
    isMutation: true,
    signal,
    httpFallback: (sig) =>
      requestInspectorJson<InspectorExecutionResult>("init", {
        method: "POST",
        headers: {
          "Content-Type": "application/json",
          "X-CSRF-Token": csrfToken,
        },
        body: JSON.stringify(payload),
        signal: sig,
      }),
  });
}

export function inspectorRender(
  payload: InspectorBaseRequest,
  csrfToken: string,
  signal?: AbortSignal,
): Promise<InspectorExecutionResult> {
  return inspectorTransport<InspectorExecutionResult>({
    method: "catalog.scripts.inspector.render",
    params: payload as unknown as Record<string, unknown>,
    csrfToken,
    isMutation: true,
    signal,
    httpFallback: (sig) =>
      requestInspectorJson<InspectorExecutionResult>("render", {
        method: "POST",
        headers: {
          "Content-Type": "application/json",
          "X-CSRF-Token": csrfToken,
        },
        body: JSON.stringify(payload),
        signal: sig,
      }),
  });
}

export function inspectorEvent(
  payload: InspectorEventRequest,
  csrfToken: string,
  signal?: AbortSignal,
): Promise<InspectorExecutionResult> {
  return inspectorTransport<InspectorExecutionResult>({
    method: "catalog.scripts.inspector.event",
    params: payload as unknown as Record<string, unknown>,
    csrfToken,
    isMutation: true,
    signal,
    httpFallback: (sig) =>
      requestInspectorJson<InspectorExecutionResult>("event", {
        method: "POST",
        headers: {
          "Content-Type": "application/json",
          "X-CSRF-Token": csrfToken,
        },
        body: JSON.stringify(payload),
        signal: sig,
      }),
  });
}

export function listEntityPickerOptions(
  query: { entityType: string; q?: string; tags?: string[] },
  signal?: AbortSignal,
): Promise<{ items: EntityPickerOption[] }> {
  const tagsParam = query.tags && query.tags.length > 0 ? query.tags.join(",") : undefined;
  const qs = new URLSearchParams({ entityType: query.entityType });
  if (query.q?.trim()) qs.set("q", query.q.trim());
  if (tagsParam) qs.set("tags", tagsParam);
  return inspectorTransport<{ items: EntityPickerOption[] }>({
    method: "catalog.scripts.inspector.entityOptions",
    params: {
      entityType: query.entityType,
      ...(query.q?.trim() ? { q: query.q.trim() } : {}),
      ...(tagsParam ? { tags: tagsParam } : {}),
    },
    signal,
    httpFallback: (sig) =>
      requestInspectorJson<{ items: EntityPickerOption[] }>(`entity-options?${qs.toString()}`, {
        method: "GET",
        signal: sig,
      }),
  });
}
