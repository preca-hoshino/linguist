import { useEffect, useState } from "react";
import { wsClient } from "@/lib/ws-client";
import type { RequestPhase } from "@/features/logs/lifecycle";

export interface LiveMcpRequest {
  requestUid: string;
  attemptUid: string | null;
  version: number;
  phase: RequestPhase;
  createdAt: string;
  updatedAt: string;
  mcpEndpointId: string;
  mcpEndpointSlug: string;
  mcpEndpointName: string;
  mcpEndpointIcon: string;
  mcpServerId: string;
  mcpServerSlug: string;
  mcpServerName: string;
  mcpServerIcon: string;
  transportType: string;
  rpcMethod: string;
  callKind: string;
  toolName: string | null;
  attemptIndex: number;
  isFallback: boolean;
  statusCode: number | null;
  errorLayer: string | null;
  isStream: boolean;
}

const MAX_ITEMS = 256;
const TERMINAL_TTL_MS = 60_000;
const EMPTY: LiveMcpRequest[] = [];

export function useLiveMcpRequests(enabled: boolean): LiveMcpRequest[] {
  const [items, setItems] = useState<LiveMcpRequest[]>(EMPTY);

  useEffect(() => {
    if (!enabled) return;
    let records = new Map<string, LiveMcpRequest>();
    let frame: number | undefined;
    const publish = () => {
      if (frame !== undefined) return;
      frame = window.requestAnimationFrame(() => {
        frame = undefined;
        setItems([...records.values()]);
      });
    };
    const unsubscribe = wsClient.subscribe("stats.mcpRequestLifecycle", {}, (payload, mode) => {
      if (mode === "snapshot") {
        const snapshot = payload as { items: LiveMcpRequest[] };
        records = new Map(snapshot.items.map((item) => {
          const previous = records.get(item.requestUid);
          return [item.requestUid, previous && previous.version > item.version ? previous : item];
        }));
      } else {
        const { item } = payload as { item: LiveMcpRequest };
        if ((records.get(item.requestUid)?.version ?? 0) >= item.version) return;
        records.delete(item.requestUid);
        records.set(item.requestUid, item);
        if (records.size > MAX_ITEMS) {
          const oldest = records.keys().next().value;
          if (oldest !== undefined) records.delete(oldest);
        }
      }
      publish();
    });
    const timer = window.setInterval(() => {
      const cutoff = Date.now() - TERMINAL_TTL_MS;
      const before = records.size;
      for (const [key, item] of records) {
        if ((item.phase === "completed" || item.phase === "failed") && Date.parse(item.updatedAt) <= cutoff) records.delete(key);
      }
      if (before !== records.size) publish();
    }, 5000);
    return () => {
      unsubscribe();
      window.clearInterval(timer);
      if (frame !== undefined) window.cancelAnimationFrame(frame);
    };
  }, [enabled]);

  return enabled ? items : EMPTY;
}
