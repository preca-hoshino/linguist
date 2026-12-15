import { Globe, Radio, Terminal } from "lucide-react";

const TRANSPORT_LABELS: Partial<Record<string, string>> = {
  streamable_http: "Streamable HTTP",
  sse: "Legacy SSE",
  stdio: "Stdio",
  builtin: "Builtin",
};

export function McpTransportLabel({ type }: { type: string }) {
  const Icon = type === "sse" ? Radio : type === "stdio" ? Terminal : Globe;
  const label = TRANSPORT_LABELS[type] ?? type;

  return (
    <span className="inline-flex items-center gap-1.5 text-[13px] font-medium text-foreground">
      <Icon className="size-4 shrink-0 text-muted-foreground" />
      <span>{label}</span>
    </span>
  );
}
