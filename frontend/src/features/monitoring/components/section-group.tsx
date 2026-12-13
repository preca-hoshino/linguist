import type { ReactNode } from "react";
import { cn } from "@/lib/utils";

interface SectionGroupProps {
  title: string;
  subtitle?: string;
  controls?: ReactNode;
  columns?: 2 | 3;
  children: ReactNode;
}

export function SectionGroup({
  title,
  subtitle,
  controls,
  columns = 3,
  children,
}: SectionGroupProps) {
  return (
    <section className="space-y-3">
      <div className="flex flex-wrap items-end justify-between gap-2">
        <div className="min-w-0 space-y-0.5">
          <h2 className="text-sm font-semibold tracking-tight text-foreground">{title}</h2>
          {subtitle ? <p className="text-xs text-muted-foreground">{subtitle}</p> : null}
        </div>
        {controls ? <div className="flex flex-wrap items-center gap-2">{controls}</div> : null}
      </div>
      <div
        className={cn(
          "grid grid-cols-1 gap-4 md:grid-cols-2",
          columns === 3 && "xl:grid-cols-3",
        )}
      >
        {children}
      </div>
    </section>
  );
}
