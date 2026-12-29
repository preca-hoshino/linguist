/**
 * Batched read client for `POST /api/v1/batch:read`.
 *
 * Progressive pages use `mode: "stream"` so each operation result is applied as soon as
 * its NDJSON line arrives instead of waiting for the slowest query in the batch.
 */

export const BATCH_READ_PATH = "/api/v1/batch:read";

export interface BatchRequestItem {
  id: string;
  op: string;
  params?: Record<string, unknown>;
}

export interface BatchResponseItem<T = unknown> {
  id: string;
  status: number;
  body: T;
}

export interface BatchStreamOptions {
  onItem: (item: BatchResponseItem) => void;
  onDone?: () => void;
  signal?: AbortSignal;
}

export type ParsedBatchLine =
  | { kind: "item"; item: BatchResponseItem }
  | { kind: "done" }
  | { kind: "invalid" };

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

/** Splits a streaming buffer into complete newline-delimited JSON lines plus the remainder. */
export function drainNdjsonLines(buffer: string): { lines: string[]; rest: string } {
  const parts = buffer.split("\n");
  const rest = parts.pop() ?? "";
  const lines: string[] = [];
  for (const part of parts) {
    const trimmed = part.trim();
    if (trimmed) {
      lines.push(trimmed);
    }
  }
  return { lines, rest };
}

/** Parses one NDJSON line emitted by the batch stream endpoint. */
export function parseBatchLine(line: string): ParsedBatchLine {
  let parsed: unknown;
  try {
    parsed = JSON.parse(line);
  } catch {
    return { kind: "invalid" };
  }
  if (!isRecord(parsed)) {
    return { kind: "invalid" };
  }
  if (parsed.done === true) {
    return { kind: "done" };
  }
  if (typeof parsed.id === "string" && typeof parsed.status === "number" && "body" in parsed) {
    return { kind: "item", item: { id: parsed.id, status: parsed.status, body: parsed.body } };
  }
  return { kind: "invalid" };
}

/** Extracts a displayable message from a standardized error body. */
export function batchErrorMessage(body: unknown, fallback = "request_failed"): string {
  if (isRecord(body)) {
    if (typeof body.error === "string") {
      return body.error;
    }
    if (typeof body.message === "string") {
      return body.message;
    }
  }
  return fallback;
}

async function readErrorMessage(res: Response): Promise<string> {
  try {
    const text = await res.text();
    const parsed: unknown = JSON.parse(text);
    if (isRecord(parsed)) {
      if (typeof parsed.message === "string") {
        return parsed.message;
      }
      if (typeof parsed.error === "string") {
        return parsed.error;
      }
    }
  } catch {
    // Fall back to the HTTP status line below.
  }
  return `HTTP ${res.status}`;
}

function emitLine(line: string, onItem: (item: BatchResponseItem) => void): void {
  const trimmed = line.trim();
  if (!trimmed) {
    return;
  }
  const parsed = parseBatchLine(trimmed);
  if (parsed.kind === "item") {
    onItem(parsed.item);
  }
}

/**
 * Streams a batch read request and invokes `onItem` as each operation result arrives.
 */
export async function streamBatchRead(
  requests: BatchRequestItem[],
  options: BatchStreamOptions,
): Promise<void> {
  const res = await fetch(BATCH_READ_PATH, {
    method: "POST",
    credentials: "same-origin",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ requests, mode: "stream" }),
    signal: options.signal,
  });
  if (!res.ok) {
    throw new Error(await readErrorMessage(res));
  }
  const consume = (chunk: string, flushTail: boolean): string => {
    const { lines, rest } = drainNdjsonLines(chunk);
    for (const line of lines) {
      emitLine(line, options.onItem);
    }
    if (flushTail && rest.trim()) {
      emitLine(rest, options.onItem);
      return "";
    }
    return rest;
  };
  if (!res.body) {
    consume(await res.text(), true);
    options.onDone?.();
    return;
  }
  const reader = res.body.getReader();
  const decoder = new TextDecoder();
  let buffer = "";
  for (;;) {
    const { value, done } = await reader.read();
    if (value) {
      buffer += decoder.decode(value, { stream: true });
      buffer = consume(buffer, false);
    }
    if (done) {
      break;
    }
  }
  consume(buffer, true);
  options.onDone?.();
}
