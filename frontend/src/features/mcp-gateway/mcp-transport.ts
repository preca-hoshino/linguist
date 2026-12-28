const TRANSPORT_LABELS: Partial<Record<string, string>> = {
  streamable_http: "Streamable HTTP",
  sse: "Legacy SSE",
  stdio: "Stdio",
  builtin: "Builtin",
};

export function mcpTransportLabel(type: string): string {
  return TRANSPORT_LABELS[type] ?? type;
}
