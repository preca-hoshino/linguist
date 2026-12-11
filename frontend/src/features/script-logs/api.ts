import type { ScriptLogsResponse } from "./types";

export async function fetchScriptLogs(params: Record<string, string | number | undefined>, signal?: AbortSignal): Promise<ScriptLogsResponse> {
  const query = new URLSearchParams();
  for (const [key, value] of Object.entries(params)) {
    if (value !== undefined && value !== "") query.set(key, String(value));
  }
  const response = await fetch(`/api/v1/stats/script-logs?${query.toString()}`, { credentials: "same-origin", signal });
  if (!response.ok) throw new Error(`HTTP ${response.status}`);
  return await response.json() as ScriptLogsResponse;
}
