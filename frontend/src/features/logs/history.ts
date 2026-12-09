import type { RecentRequestItem, RecentRequestsResponse } from "@/features/dashboard/types";

function sameFields<T extends object>(a: T, b: T): boolean {
  if (a === b) return true;
  const keys = Object.keys(a) as (keyof T)[];
  return keys.length === Object.keys(b).length
    && keys.every((key) => Object.hasOwn(b, key) && Object.is(a[key], b[key]));
}

function sameRequest(a: RecentRequestItem, b: RecentRequestItem): boolean {
  if (a === b) return true;
  const keys = Object.keys(a) as (keyof RecentRequestItem)[];
  return keys.length === Object.keys(b).length && keys.every((key) => Object.hasOwn(b, key)
    && (key === "extraTokens" ? sameFields(a.extraTokens, b.extraTokens) : Object.is(a[key], b[key])));
}

function reuseItems<T>(previous: T[], incoming: T[], key: (item: T) => string, equal: (a: T, b: T) => boolean): T[] {
  const byKey = new Map(previous.map((item) => [key(item), item]));
  let unchanged = previous.length === incoming.length;
  const result = incoming.map((item, index) => {
    const old = byKey.get(key(item));
    const value = old !== undefined && equal(old, item) ? old : item;
    if (value !== previous[index]) unchanged = false;
    return value;
  });
  return unchanged ? previous : result;
}

/** Preserve unchanged row and catalog identities across push snapshots and polling. */
export function reconcileRecentRequests(previous: RecentRequestsResponse | undefined, incoming: RecentRequestsResponse): RecentRequestsResponse {
  if (!previous) return incoming;
  const reconciled = {
    ...incoming,
    items: reuseItems(previous.items, incoming.items, (item) => item.requestUid, sameRequest),
    projects: reuseItems(previous.projects, incoming.projects, (item) => item.id, sameFields),
    providers: reuseItems(previous.providers, incoming.providers, (item) => item.id, sameFields),
    models: reuseItems(previous.models, incoming.models, (item) => item.id, sameFields),
  };
  return sameFields(previous, reconciled) ? previous : reconciled;
}
