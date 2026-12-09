import { useEffect, useState } from "react";
import { wsClient } from "@/lib/ws-client";
import { isTerminal, type LiveRequest } from "./lifecycle";

const MAX_LIVE_REQUESTS = 1024;
const TERMINAL_TTL_MS = 60_000;
interface LiveRequestsSnapshot {
  items: LiveRequest[];
  finishedRoots: ReadonlyMap<string, string>;
}

const EMPTY: LiveRequestsSnapshot = { items: [], finishedRoots: new Map() };

export function useLiveRequests(enabled: boolean): LiveRequestsSnapshot {
  const [snapshot, setSnapshot] = useState(EMPTY);

  useEffect(() => {
    if (!enabled) {
      setSnapshot(EMPTY);
      return;
    }

    let records = new Map<string, LiveRequest>();
    let finishedRoots = EMPTY.finishedRoots;
    const pendingFinishes = new Map<string, string>();
    let frame: number | undefined;

    const rememberFinish = (item: LiveRequest) => {
      if (item.attemptUid && isTerminal(item.phase) && !finishedRoots.has(item.attemptUid)) {
        pendingFinishes.set(item.attemptUid, item.requestUid);
      }
    };
    const publish = () => {
      if (frame !== undefined) return;
      // Apply every versioned event, but give React at most one snapshot per frame.
      frame = window.requestAnimationFrame(() => {
        frame = undefined;
        // Keep the final attempt on the same row when the history snapshot replaces it.
        if (pendingFinishes.size) {
          finishedRoots = new Map([...finishedRoots, ...pendingFinishes].slice(-MAX_LIVE_REQUESTS));
          pendingFinishes.clear();
        }
        setSnapshot({ items: [...records.values()], finishedRoots });
      });
    };

    const unsubscribe = wsClient.subscribe("stats.requestLifecycle", {}, (payload, mode) => {
      if (mode === "snapshot") {
        const { items } = payload as { items: LiveRequest[] };
        items.forEach(rememberFinish);
        const ordered = [...items].sort((a, b) => a.updatedAt.localeCompare(b.updatedAt));
        records = new Map(ordered.slice(-MAX_LIVE_REQUESTS).map((item) => {
          const old = records.get(item.requestUid);
          return [item.requestUid, old?.version === item.version && old.updatedAt === item.updatedAt ? old : item];
        }));
      } else {
        const { item } = payload as { item: LiveRequest };
        const previous = records.get(item.requestUid);
        if (previous && previous.version >= item.version) return;
        rememberFinish(item);
        // Keep the least recently updated item at the front for cheap eviction.
        records.delete(item.requestUid);
        records.set(item.requestUid, item);
        if (records.size > MAX_LIVE_REQUESTS) {
          const oldest = records.keys().next().value;
          if (oldest !== undefined) records.delete(oldest);
        }
      }
      publish();
    });

    const prune = window.setInterval(() => {
      const cutoff = Date.now() - TERMINAL_TTL_MS;
      const before = records.size;
      for (const [key, item] of records) {
        if (isTerminal(item.phase) && Date.parse(item.updatedAt) <= cutoff) records.delete(key);
      }
      if (records.size !== before) publish();
    }, 5000);

    return () => {
      unsubscribe();
      window.clearInterval(prune);
      if (frame !== undefined) window.cancelAnimationFrame(frame);
    };
  }, [enabled]);

  return enabled ? snapshot : EMPTY;
}
