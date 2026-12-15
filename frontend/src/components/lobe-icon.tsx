import { useState } from "react";
import { Cpu } from "lucide-react";
import { cn } from "@/lib/utils";

interface LobeIconProps {
  slug: string;
  label: string;
  size?: number;
  className?: string;
  loading?: "eager" | "lazy";
}

const PALETTE = ["#4B7FFF", "#0EA5E9", "#10B981", "#6366F1", "#F59E0B", "#EC4899"] as const;

function monogramColor(seed: string): string {
  let hash = 0;
  for (let i = 0; i < seed.length; i += 1) {
    hash = (hash * 31 + seed.charCodeAt(i)) | 0;
  }
  return PALETTE[Math.abs(hash) % PALETTE.length] ?? "#4B7FFF";
}

export function LobeIcon({
  slug,
  label,
  size = 20,
  className,
  loading = "eager",
}: LobeIconProps) {
  const normalized = slug.trim().toLowerCase().replace(/\.svg$/, "");
  const isLobe = !normalized.includes(":") || normalized.startsWith("lobehub:");
  const fallbackBase = isLobe && normalized.endsWith("-color")
    ? normalized.slice(0, -"-color".length)
    : "";

  const [failedState, setFailedState] = useState<{
    slug: string;
    step: "primary" | "mono" | "badge";
  } | null>(null);

  if (normalized === "system" || normalized === "__system__") {
    return (
      <span
        aria-label={label}
        className={cn("inline-flex shrink-0 items-center justify-center text-foreground", className)}
        style={{ width: size, height: size }}
      >
        <Cpu style={{ width: size, height: size }} className="shrink-0" aria-hidden="true" />
      </span>
    );
  }

  const step: "primary" | "mono" | "badge" = !normalized
    ? "badge"
    : failedState?.slug === normalized
      ? failedState.step
      : "primary";

  if (step === "badge") {
    const ch = (label.trim().charAt(0) || slug.trim().charAt(0) || "M").toUpperCase();
    return (
      <span
        aria-label={label}
        className={cn(
          "inline-grid shrink-0 place-items-center font-semibold text-white",
          className,
        )}
        style={{
          width: size,
          height: size,
          borderRadius: Math.max(4, Math.round(size * 0.28)),
          backgroundColor: monogramColor(label || slug),
          fontSize: Math.max(10, Math.round(size * 0.55)),
        }}
      >
        {ch}
      </span>
    );
  }

  const activeSlug = step === "primary" ? normalized : fallbackBase;
  const isMonochrome = activeSlug.startsWith("simpleicons:") ||
    (isLobe && !activeSlug.endsWith("-color"));

  return (
    <span
      className={cn(
        "inline-flex shrink-0 items-center justify-center",
        className,
      )}
      style={{ width: size, height: size }}
    >
      <img
        src={`/icons/${encodeURIComponent(activeSlug)}.${activeSlug.startsWith("custom:") ? "webp" : "svg"}`}
        alt={label}
        width={size}
        height={size}
        loading={loading}
        decoding="async"
        className={cn("object-contain", isMonochrome && "dark:invert")}
        style={{
          width: size,
          height: size,
          borderRadius: Math.max(3, Math.round(size * 0.2)),
        }}
        onError={() => {
          if (step === "primary" && fallbackBase) {
            setFailedState({ slug: normalized, step: "mono" });
          } else {
            setFailedState({ slug: normalized, step: "badge" });
          }
        }}
      />
    </span>
  );
}
