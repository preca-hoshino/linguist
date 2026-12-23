import type { JsonObject, JsonValue } from "@/features/catalog/types";

type PathSegment = { kind: "key"; key: string } | { kind: "index"; index: number };

const FORBIDDEN_KEYS = new Set(["__proto__", "prototype", "constructor"]);

export function parseConfigPath(path: string): PathSegment[] {
  const segments: PathSegment[] = [];
  const regex = /([^.[\]]+)|\[(\d+)\]/g;
  let match: RegExpExecArray | null = regex.exec(path);
  while (match !== null) {
    if (match[1] !== undefined) {
      if (FORBIDDEN_KEYS.has(match[1])) {
        return [];
      }
      segments.push({ kind: "key", key: match[1] });
    } else if (match[2] !== undefined) {
      segments.push({ kind: "index", index: Number.parseInt(match[2], 10) });
    }
    match = regex.exec(path);
  }
  return segments;
}

export function getConfigPath(config: JsonObject | undefined, path: string): JsonValue | undefined {
  if (!config) return undefined;
  const segs = parseConfigPath(path);
  if (segs.length === 0) return undefined;
  let current: JsonValue | undefined = config;
  for (const seg of segs) {
    if (current === null || current === undefined || typeof current !== "object") {
      return undefined;
    }
    if (seg.kind === "key") {
      if (Array.isArray(current)) return undefined;
      current = current[seg.key];
    } else {
      if (!Array.isArray(current)) return undefined;
      current = current[seg.index];
    }
  }
  return current;
}

export function setConfigPath(
  config: JsonObject | undefined,
  path: string,
  value: JsonValue,
): JsonObject {
  const segs = parseConfigPath(path);
  const root: JsonObject = config ? structuredClone(config) : {};
  if (segs.length === 0) return root;

  let cursor: JsonObject | JsonValue[] = root;
  for (let i = 0; i < segs.length - 1; i += 1) {
    const seg = segs[i];
    const next = segs[i + 1];
    if (!seg || !next) break;
    if (seg.kind === "key") {
      if (Array.isArray(cursor)) return root;
      const existing = cursor[seg.key];
      if (next.kind === "index") {
        if (!Array.isArray(existing)) {
          cursor[seg.key] = [];
        }
        cursor = cursor[seg.key] as JsonValue[];
      } else {
        if (!existing || typeof existing !== "object" || Array.isArray(existing)) {
          cursor[seg.key] = {};
        }
        cursor = cursor[seg.key] as JsonObject;
      }
    } else {
      if (!Array.isArray(cursor)) return root;
      while (cursor.length <= seg.index) {
        cursor.push(null);
      }
      const existing = cursor[seg.index];
      if (next.kind === "index") {
        if (!Array.isArray(existing)) {
          cursor[seg.index] = [];
        }
        cursor = cursor[seg.index] as JsonValue[];
      } else {
        if (!existing || typeof existing !== "object" || Array.isArray(existing)) {
          cursor[seg.index] = {};
        }
        cursor = cursor[seg.index] as JsonObject;
      }
    }
  }

  const last = segs[segs.length - 1];
  if (!last) return root;
  if (last.kind === "key" && !Array.isArray(cursor)) {
    cursor[last.key] = value;
  } else if (last.kind === "index" && Array.isArray(cursor)) {
    while (cursor.length <= last.index) {
      cursor.push(null);
    }
    cursor[last.index] = value;
  }
  return root;
}

const ON_INSPECTOR_EXPORT_RE = /export\s+(?:async\s+)?function\s+onInspector\b/;

export function scriptHasInspectorSource(code: string | undefined, hasInspectorFlag?: boolean): boolean {
  if (hasInspectorFlag) return true;
  if (!code) return false;
  return ON_INSPECTOR_EXPORT_RE.test(code);
}
