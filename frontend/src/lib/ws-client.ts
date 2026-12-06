export type WsConnectionStatus =
  | "idle"
  | "connecting"
  | "connected"
  | "reconnecting"
  | "fallback_http"
  | "unauthorized";

export interface WsErrorInfo {
  status: number;
  code: string;
  message?: string;
}

export class WsRpcError extends Error {
  constructor(
    readonly status: number,
    readonly code: string,
    readonly detail?: string,
  ) {
    super(detail ? `${code}: ${detail}` : code);
  }
}

export type PushMode = "snapshot" | "delta";

interface HelloFrame {
  type: "hello";
  protocolVersion: number;
  serverTime: number;
  heartbeatIntervalMs: number;
  catalogRevision: number;
}

interface ResFrame {
  type: "res";
  id: string;
  ok: boolean;
  data?: unknown;
  error?: WsErrorInfo;
}

interface SubAckFrame {
  type: "sub_ack";
  id: string;
  subId: string;
  ok: boolean;
  error?: WsErrorInfo;
}

interface PushFrame {
  type: "push";
  subId: string;
  topic: string;
  seq: number;
  ts: number;
  mode: PushMode;
  data: unknown;
}

interface EventFrame {
  type: "event";
  event: string;
  data: unknown;
}

interface PongFrame {
  type: "pong";
  ts: number;
  serverTs: number;
}

type ServerFrame =
  | HelloFrame
  | ResFrame
  | SubAckFrame
  | PushFrame
  | EventFrame
  | PongFrame;

interface PendingRpc {
  resolve: (value: unknown) => void;
  reject: (reason: Error) => void;
  timer: number;
}

interface ActiveSub {
  subId: string;
  topic: string;
  params: Record<string, unknown>;
  onData: (data: unknown, mode: PushMode) => void;
  onError?: (err: WsRpcError) => void;
}

const FALLBACK_AFTER_FAILURES = 3;
const MAX_BACKOFF_MS = 10_000;

function wsEndpointUrl(): string {
  const proto = window.location.protocol === "https:" ? "wss:" : "ws:";
  return `${proto}//${window.location.host}/api/v1/ws`;
}

export class LinguistWsClient {
  private ws: WebSocket | null = null;
  private status: WsConnectionStatus = "idle";
  private rttMs: number | null = null;
  private catalogRevision: number | null = null;
  private consecutiveFailures = 0;
  private seqCounter = 0;
  private manualClose = false;
  private reconnectTimer: number | null = null;
  private heartbeatTimer: number | null = null;
  private heartbeatIntervalMs = 20_000;
  private listenersBound = false;

  private readonly pendingRpcs = new Map<string, PendingRpc>();
  private readonly pendingSubAcks = new Map<string, string>();
  private readonly activeSubs = new Map<string, ActiveSub>();
  private readonly statusListeners = new Set<(status: WsConnectionStatus, rttMs: number | null) => void>();
  private readonly eventListeners = new Map<string, Set<(data: unknown) => void>>();

  getStatus(): WsConnectionStatus {
    return this.status;
  }

  getRttMs(): number | null {
    return this.rttMs;
  }

  getCatalogRevision(): number | null {
    return this.catalogRevision;
  }

  isConnected(): boolean {
    return this.status === "connected" && this.ws?.readyState === WebSocket.OPEN;
  }

  subscribeStatus(listener: (status: WsConnectionStatus, rttMs: number | null) => void): () => void {
    this.statusListeners.add(listener);
    listener(this.status, this.rttMs);
    return () => {
      this.statusListeners.delete(listener);
    };
  }

  onEvent(eventName: string, listener: (data: unknown) => void): () => void {
    let set = this.eventListeners.get(eventName);
    if (!set) {
      set = new Set();
      this.eventListeners.set(eventName, set);
    }
    set.add(listener);
    return () => {
      set.delete(listener);
    };
  }

  connect(): void {
    if (typeof window === "undefined") return;
    if (this.ws && (this.ws.readyState === WebSocket.OPEN || this.ws.readyState === WebSocket.CONNECTING)) {
      return;
    }
    this.manualClose = false;
    this.bindWindowListeners();
    this.clearReconnectTimer();
    this.setStatus(this.consecutiveFailures >= FALLBACK_AFTER_FAILURES ? "fallback_http" : "connecting");
    this.openSocket();
  }

  reconnectNow(): void {
    this.manualClose = false;
    this.consecutiveFailures = 0;
    this.clearReconnectTimer();
    this.closeSocketOnly();
    this.setStatus("connecting");
    this.openSocket();
  }

  disconnect(): void {
    this.manualClose = true;
    this.clearReconnectTimer();
    this.clearHeartbeatTimer();
    this.rejectAllPending(new WsRpcError(499, "ws_disconnected", "WebSocket disconnected"));
    this.closeSocketOnly();
    this.setStatus("idle");
  }

  async request<T>(
    method: string,
    params: Record<string, unknown> = {},
    options?: {
      csrfToken?: string;
      signal?: AbortSignal;
      timeoutMs?: number;
    },
  ): Promise<T> {
    if (options?.signal?.aborted) {
      throw new DOMException("Aborted", "AbortError");
    }
    if (!this.ws || this.ws.readyState !== WebSocket.OPEN) {
      throw new WsRpcError(503, "ws_not_connected", "WebSocket is not connected");
    }

    const id = this.nextId("rpc");
    const timeoutMs = options?.timeoutMs ?? 15_000;

    return new Promise<T>((resolve, reject) => {
      const cleanupAbort = () => {
        if (options?.signal) {
          options.signal.removeEventListener("abort", onAbort);
        }
      };

      const onAbort = () => {
        const entry = this.pendingRpcs.get(id);
        if (entry) {
          window.clearTimeout(entry.timer);
          this.pendingRpcs.delete(id);
        }
        cleanupAbort();
        reject(new DOMException("Aborted", "AbortError"));
      };

      if (options?.signal) {
        options.signal.addEventListener("abort", onAbort, { once: true });
      }

      const timer = window.setTimeout(() => {
        this.pendingRpcs.delete(id);
        cleanupAbort();
        reject(new WsRpcError(504, "ws_rpc_timeout", `RPC ${method} timed out`));
      }, timeoutMs);

      this.pendingRpcs.set(id, {
        resolve: (val) => {
          cleanupAbort();
          resolve(val as T);
        },
        reject: (err) => {
          cleanupAbort();
          reject(err);
        },
        timer,
      });

      const payload: Record<string, unknown> = {
        type: "req",
        id,
        method,
        params,
      };
      if (options?.csrfToken) {
        payload.csrfToken = options.csrfToken;
      }

      try {
        this.ws?.send(JSON.stringify(payload));
      } catch (err) {
        this.pendingRpcs.delete(id);
        window.clearTimeout(timer);
        cleanupAbort();
        reject(
          new WsRpcError(
            503,
            "ws_send_failed",
            err instanceof Error ? err.message : "Failed to send WebSocket frame",
          ),
        );
      }
    });
  }

  subscribe(
    topic: string,
    params: Record<string, unknown>,
    onData: (data: unknown, mode: PushMode) => void,
    onError?: (err: WsRpcError) => void,
  ): () => void {
    const subId = this.nextId("sub");
    const entry: ActiveSub = {
      subId,
      topic,
      params,
      onData,
      onError,
    };
    this.activeSubs.set(subId, entry);

    if (this.ws?.readyState === WebSocket.OPEN) {
      this.sendSubscribeFrame(entry);
    }

    return () => {
      this.activeSubs.delete(subId);
      if (this.ws?.readyState === WebSocket.OPEN) {
        try {
          this.ws.send(JSON.stringify({ type: "unsub", subId }));
        } catch {
          // Ignore send errors while closing.
        }
      }
    };
  }

  private openSocket(): void {
    let socket: WebSocket;
    try {
      socket = new WebSocket(wsEndpointUrl());
    } catch {
      this.handleDisconnect();
      return;
    }
    this.ws = socket;

    socket.onopen = () => {
      this.consecutiveFailures = 0;
    };

    socket.onmessage = (event) => {
      if (typeof event.data !== "string") return;
      let frame: ServerFrame;
      try {
        frame = JSON.parse(event.data) as ServerFrame;
      } catch {
        return;
      }
      this.handleServerFrame(frame);
    };

    socket.onclose = (event) => {
      if (this.ws === socket) {
        this.ws = null;
      }
      this.clearHeartbeatTimer();
      this.rejectAllPending(new WsRpcError(503, "ws_closed", "WebSocket connection closed"));
      if (this.manualClose) return;
      if (event.code === 4401) {
        this.setStatus("unauthorized");
        return;
      }
      this.handleDisconnect();
    };

    socket.onerror = () => {
      // `onclose` will follow and handle reconnect/fallback.
    };
  }

  private handleServerFrame(frame: ServerFrame): void {
    switch (frame.type) {
      case "hello": {
        this.heartbeatIntervalMs = Math.max(5000, frame.heartbeatIntervalMs || 20_000);
        this.catalogRevision = frame.catalogRevision;
        this.setStatus("connected");
        this.startHeartbeat();
        for (const sub of this.activeSubs.values()) {
          this.sendSubscribeFrame(sub);
        }
        break;
      }
      case "res": {
        const pending = this.pendingRpcs.get(frame.id);
        if (!pending) return;
        this.pendingRpcs.delete(frame.id);
        window.clearTimeout(pending.timer);
        if (frame.ok) {
          pending.resolve(frame.data);
        } else {
          const err = frame.error ?? { status: 500, code: "ws_error" };
          pending.reject(new WsRpcError(err.status, err.code, err.message));
        }
        break;
      }
      case "sub_ack": {
        this.pendingSubAcks.delete(frame.id);
        if (!frame.ok && frame.error) {
          const sub = this.activeSubs.get(frame.subId);
          sub?.onError?.(new WsRpcError(frame.error.status, frame.error.code, frame.error.message));
        }
        break;
      }
      case "push": {
        const sub = this.activeSubs.get(frame.subId);
        sub?.onData(frame.data, frame.mode);
        break;
      }
      case "event": {
        if (frame.event === "catalog.changed" && typeof frame.data === "object" && frame.data !== null) {
          const rev = (frame.data as { revision?: unknown }).revision;
          if (typeof rev === "number") {
            this.catalogRevision = rev;
          }
        }
        if (frame.event === "auth.revoked") {
          this.manualClose = true;
          this.setStatus("unauthorized");
          this.closeSocketOnly();
        }
        const listeners = this.eventListeners.get(frame.event);
        if (listeners) {
          for (const listener of listeners) {
            listener(frame.data);
          }
        }
        break;
      }
      case "pong": {
        this.rttMs = Math.max(0, Date.now() - frame.ts);
        this.notifyStatus();
        break;
      }
    }
  }

  private sendSubscribeFrame(sub: ActiveSub): void {
    if (this.ws?.readyState !== WebSocket.OPEN) return;
    const id = this.nextId("subreq");
    this.pendingSubAcks.set(id, sub.subId);
    try {
      this.ws.send(
        JSON.stringify({
          type: "sub",
          id,
          subId: sub.subId,
          topic: sub.topic,
          params: sub.params,
        }),
      );
    } catch {
      this.pendingSubAcks.delete(id);
    }
  }

  private handleDisconnect(): void {
    this.consecutiveFailures += 1;
    if (this.consecutiveFailures >= FALLBACK_AFTER_FAILURES) {
      this.setStatus("fallback_http");
    } else {
      this.setStatus("reconnecting");
    }
    const baseDelay =
      this.consecutiveFailures >= FALLBACK_AFTER_FAILURES
        ? 15_000
        : Math.min(MAX_BACKOFF_MS, 500 * 2 ** (this.consecutiveFailures - 1));
    const jitter = Math.round(Math.random() * 400);
    this.clearReconnectTimer();
    this.reconnectTimer = window.setTimeout(() => {
      if (!this.manualClose && this.status !== "unauthorized") {
        this.openSocket();
      }
    }, baseDelay + jitter);
  }

  private startHeartbeat(): void {
    this.clearHeartbeatTimer();
    this.sendPing();
    this.heartbeatTimer = window.setInterval(() => {
      this.sendPing();
    }, this.heartbeatIntervalMs);
  }

  private sendPing(): void {
    if (this.ws?.readyState !== WebSocket.OPEN) return;
    try {
      this.ws.send(JSON.stringify({ type: "ping", ts: Date.now() }));
    } catch {
      // Ignore ping failures.
    }
  }

  private bindWindowListeners(): void {
    if (this.listenersBound || typeof window === "undefined") return;
    this.listenersBound = true;
    window.addEventListener("online", () => {
      if (!this.manualClose && this.status !== "connected" && this.status !== "unauthorized") {
        this.reconnectNow();
      }
    });
    document.addEventListener("visibilitychange", () => {
      if (
        document.visibilityState === "visible" &&
        !this.manualClose &&
        this.status !== "connected" &&
        this.status !== "unauthorized"
      ) {
        this.reconnectNow();
      }
    });
  }

  private closeSocketOnly(): void {
    if (this.ws) {
      try {
        this.ws.close(1000, "client close");
      } catch {
        // Ignore close errors.
      }
      this.ws = null;
    }
  }

  private rejectAllPending(err: WsRpcError): void {
    for (const [id, pending] of this.pendingRpcs.entries()) {
      window.clearTimeout(pending.timer);
      pending.reject(err);
      this.pendingRpcs.delete(id);
    }
  }

  private clearReconnectTimer(): void {
    if (this.reconnectTimer !== null) {
      window.clearTimeout(this.reconnectTimer);
      this.reconnectTimer = null;
    }
  }

  private clearHeartbeatTimer(): void {
    if (this.heartbeatTimer !== null) {
      window.clearInterval(this.heartbeatTimer);
      this.heartbeatTimer = null;
    }
  }

  private setStatus(next: WsConnectionStatus): void {
    if (this.status === next) return;
    this.status = next;
    this.notifyStatus();
  }

  private notifyStatus(): void {
    for (const listener of this.statusListeners) {
      listener(this.status, this.rttMs);
    }
  }

  private nextId(prefix: string): string {
    this.seqCounter += 1;
    return `${prefix}-${this.seqCounter}`;
  }
}

export const wsClient = new LinguistWsClient();
