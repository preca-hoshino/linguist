import { ArrowRight } from "lucide-react";
import type { ReactNode } from "react";
import { Badge } from "@/components/ui/badge";
import { cn } from "@/lib/utils";

export interface TopologyNodeData {
  icon?: ReactNode;
  title: ReactNode;
  badge?: ReactNode;
}

export interface LogTopologyProps {
  source: TopologyNodeData;
  gateway: TopologyNodeData;
  target: TopologyNodeData;
  /** Pill label rendered on the source -> gateway edge. */
  sourceEdge?: ReactNode;
  /** Pill label rendered on the gateway -> target edge. */
  targetEdge?: ReactNode;
  /** Renders the gateway -> target edge dashed/red when the request failed upstream. */
  targetEdgeError?: boolean;
}

function TopologyNode({ icon, title, badge }: TopologyNodeData) {
  return (
    <div className="z-10 flex max-w-[250px] min-w-24 shrink-0 flex-col items-center gap-2 text-sm text-foreground">
      <div className="flex max-w-full items-center gap-2 font-semibold">
        {icon}{title}
      </div>
      {typeof badge === "string" ? (
        <Badge variant="secondary" className="max-w-full truncate text-[10px] font-normal" title={badge}>{badge}</Badge>
      ) : badge}
    </div>
  );
}

function TopologyEdge({ label, error = false }: { readonly label?: ReactNode; readonly error?: boolean }) {
  return (
    <div className="relative mx-4 flex min-w-24 flex-1 shrink-0 items-center justify-center sm:mx-6 sm:min-w-[160px]">
      <div
        className={cn(
          "absolute top-1/2 left-0 h-px w-full -translate-y-1/2",
          error
            ? "border-t border-dashed border-destructive/40 bg-transparent"
            : "bg-border",
        )}
      />
      <ArrowRight
        className={cn(
          "absolute top-1/2 -right-1 size-4 -translate-y-1/2",
          error ? "text-destructive" : "text-muted-foreground",
        )}
      />
      {label ? (
        <span className="z-10 rounded-md border bg-background px-2.5 py-0.5 text-[11px] font-medium text-muted-foreground shadow-sm">
          {label}
        </span>
      ) : null}
    </div>
  );
}

/** Three-segment request topology: caller -> Linguist gateway -> upstream target. */
export function LogTopology({
  source,
  gateway,
  target,
  sourceEdge,
  targetEdge,
  targetEdgeError = false,
}: LogTopologyProps) {
  return (
    <div className="flex max-w-full items-center justify-center overflow-x-auto px-2 py-4 sm:px-4">
      <TopologyNode {...source} />
      <TopologyEdge label={sourceEdge} />
      <TopologyNode {...gateway} />
      <TopologyEdge label={targetEdge} error={targetEdgeError} />
      <TopologyNode {...target} />
    </div>
  );
}
