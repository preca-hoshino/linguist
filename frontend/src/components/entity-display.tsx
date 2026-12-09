import type { ReactNode } from "react";
import { LobeIcon } from "@/components/lobe-icon";
import { cn } from "@/lib/utils";

/** Shared visual language for catalog and telemetry entities; links remain the caller's responsibility. */
export function EntityDisplay({
  id, slug, name, icon, subtitle, title, size = 20, className,
}: {
  id: string;
  slug?: string;
  name: string;
  icon: string;
  subtitle?: ReactNode;
  title?: string;
  size?: number;
  className?: string;
}) {
  const label = name || slug || id || "—";
  return (
    <div className={cn("flex min-w-0 items-center gap-2.5", className)} title={title ?? [label, slug, id].filter(Boolean).join(" · ")}>
      <LobeIcon key={`${id}:${icon}`} slug={icon} label={label} size={size} />
      <div className="min-w-0">
        <div className="truncate text-sm font-medium text-foreground">{label}</div>
        {subtitle && subtitle !== label ? <div className="mono truncate text-[11px] text-muted-foreground">{subtitle}</div> : null}
      </div>
    </div>
  );
}
