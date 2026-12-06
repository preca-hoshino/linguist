import { wsClient, WsRpcError } from "./ws-client";

export type TransportMode = "ws" | "http";

let currentTransportMode: TransportMode = "ws";
const modeListeners = new Set<(mode: TransportMode) => void>();

export function getTransportMode(): TransportMode {
  return currentTransportMode;
}

export function setTransportMode(mode: TransportMode): void {
  if (currentTransportMode === mode) return;
  currentTransportMode = mode;
  for (const listener of modeListeners) {
    listener(mode);
  }
}

export function subscribeTransportMode(listener: (mode: TransportMode) => void): () => void {
  modeListeners.add(listener);
  listener(currentTransportMode);
  return () => {
    modeListeners.delete(listener);
  };
}

export function isWsPreferredAndAvailable(): boolean {
  if (currentTransportMode !== "ws") return false;
  const status = wsClient.getStatus();
  return status !== "fallback_http" && status !== "unauthorized";
}

export interface TransportRpcOptions<T> {
  method: string;
  params?: Record<string, unknown>;
  csrfToken?: string;
  signal?: AbortSignal;
  isMutation?: boolean;
  httpFallback: (signal?: AbortSignal) => Promise<T>;
}

export async function transportRpc<T>(options: TransportRpcOptions<T>): Promise<T> {
  if (options.signal?.aborted) {
    throw new DOMException("Aborted", "AbortError");
  }

  if (currentTransportMode === "http" || !wsClient.isConnected()) {
    return options.httpFallback(options.signal);
  }

  try {
    return await wsClient.request<T>(options.method, options.params ?? {}, {
      csrfToken: options.csrfToken,
      signal: options.signal,
    });
  } catch (err) {
    if (err instanceof DOMException && err.name === "AbortError") {
      throw err;
    }
    if (
      !options.isMutation &&
      err instanceof WsRpcError &&
      (err.code === "ws_not_connected" ||
        err.code === "ws_closed" ||
        err.code === "ws_send_failed" ||
        err.code === "ws_rpc_timeout")
    ) {
      return options.httpFallback(options.signal);
    }
    if (
      options.isMutation &&
      err instanceof WsRpcError &&
      (err.code === "ws_not_connected" || err.code === "ws_send_failed")
    ) {
      return options.httpFallback(options.signal);
    }
    throw err;
  }
}
