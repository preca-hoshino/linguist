import { Globe, Radio, Terminal } from "lucide-react";
import { mcpTransportLabel } from "./mcp-transport";

export function McpTransportLabel({ type, compact = false }: { type: string; compact?: boolean }) {
  const Icon = type === "sse" ? Radio : type === "stdio" ? Terminal : Globe;
  const label = mcpTransportLabel(type);

  return (
    <span
      className={
        compact
          ? "inline-flex items-center gap-1 text-xs font-medium text-foreground"
          : "inline-flex items-center gap-1.5 text-[13px] font-medium text-foreground"
      }
    >
      <Icon
        className={
          compact
            ? "size-3.5 shrink-0 text-muted-foreground"
            : "size-4 shrink-0 text-muted-foreground"
        }
      />
      <span>{label}</span>
    </span>
  );
}
