import { Globe, Radio, Terminal } from "lucide-react";
import { mcpTransportLabel } from "./mcp-transport";

export function McpTransportLabel({ type }: { type: string }) {
  const Icon = type === "sse" ? Radio : type === "stdio" ? Terminal : Globe;
  const label = mcpTransportLabel(type);

  return (
    <span className="inline-flex items-center gap-1.5 text-[13px] font-medium text-foreground">
      <Icon className="size-4 shrink-0 text-muted-foreground" />
      <span>{label}</span>
    </span>
  );
}
