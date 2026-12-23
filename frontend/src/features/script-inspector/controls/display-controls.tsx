import { useState } from "react";
import { useTranslation } from "react-i18next";
import { AlertCircle, AlertTriangle, Check, CheckCircle2, Copy, Info } from "lucide-react";
import { toast } from "sonner";
import { cn } from "@/lib/utils";
import { Badge } from "@/components/ui/badge";
import type { UiControlNode, UiTone } from "../types";
import { badgeToneClasses, helpBoxToneClasses, progressBarToneClasses } from "./tone-styles";

export function HelpBoxBanner({
  title,
  message,
  tone,
}: {
  title?: string;
  message: string;
  tone: UiTone;
}) {
  const Icon =
    tone === "danger"
      ? AlertCircle
      : tone === "warning"
        ? AlertTriangle
        : tone === "success"
          ? CheckCircle2
          : Info;

  return (
    <div
      className={cn(
        "flex items-start gap-2.5 rounded-lg border px-3 py-2 text-xs leading-relaxed",
        helpBoxToneClasses(tone),
      )}
    >
      <Icon className="mt-0.5 size-3.5 shrink-0" />
      <div className="min-w-0 flex-1 space-y-0.5">
        {title ? <div className="font-medium">{title}</div> : null}
        <p className="whitespace-pre-wrap break-words opacity-95">{message}</p>
      </div>
    </div>
  );
}

export function TextControl({
  node,
}: {
  node: Extract<UiControlNode, { kind: "text" }>;
}) {
  const { t } = useTranslation();
  const [copied, setCopied] = useState(false);

  const variantClass =
    node.variant === "muted"
      ? "text-xs text-muted-foreground"
      : node.variant === "title"
        ? "text-sm font-semibold text-foreground"
        : node.variant === "mono"
          ? "mono text-xs text-foreground"
          : node.variant === "code"
            ? "mono rounded-md border border-border/70 bg-muted/50 px-2 py-1 text-xs text-foreground"
            : "text-xs text-foreground";

  return (
    <div className="flex min-w-0 items-center gap-1.5">
      <span className={cn(variantClass, node.truncate && "truncate")}>{node.content}</span>
      {node.copyable ? (
        <button
          type="button"
          aria-label={t("common.copy")}
          onClick={() => {
            void navigator.clipboard.writeText(node.content);
            setCopied(true);
            toast.success(t("common.copied"));
            setTimeout(() => {
              setCopied(false);
            }, 1400);
          }}
          className="inline-flex size-6 shrink-0 items-center justify-center rounded-md text-muted-foreground transition-colors hover:bg-accent hover:text-foreground"
        >
          {copied ? <Check className="size-3" /> : <Copy className="size-3" />}
        </button>
      ) : null}
    </div>
  );
}

export function BadgeControl({
  node,
}: {
  node: Extract<UiControlNode, { kind: "badge" }>;
}) {
  return (
    <Badge
      variant="outline"
      className={cn("h-6 px-2 text-[11px] font-medium", badgeToneClasses(node.tone))}
    >
      {node.text}
    </Badge>
  );
}

export function StatControl({
  node,
}: {
  node: Extract<UiControlNode, { kind: "stat" }>;
}) {
  return (
    <div className="flex min-w-0 flex-col rounded-lg border border-border/70 bg-background/70 px-3 py-2">
      <span className="truncate text-[11px] font-medium text-muted-foreground">{node.title}</span>
      <div className="mt-0.5 flex items-baseline gap-1">
        <span className="mono truncate text-sm font-semibold text-foreground">{node.value}</span>
        {node.unit ? (
          <span className="text-[11px] text-muted-foreground">{node.unit}</span>
        ) : null}
      </div>
      {node.hint ? (
        <span className="mt-0.5 truncate text-[10px] text-muted-foreground/85">{node.hint}</span>
      ) : null}
    </div>
  );
}

export function ProgressControl({
  node,
}: {
  node: Extract<UiControlNode, { kind: "progress" }>;
}) {
  const safeMax = node.max > 0 ? node.max : 100;
  const pct = Math.max(0, Math.min(100, (node.value / safeMax) * 100));
  return (
    <div className="w-full space-y-1">
      <div className="flex items-center justify-between text-[11px] text-muted-foreground">
        <span>{node.label ?? ""}</span>
        <span className="mono">{Math.round(pct)}%</span>
      </div>
      <div className="h-2 w-full overflow-hidden rounded-full bg-muted/80">
        <div
          className={cn("h-full rounded-full transition-all", progressBarToneClasses(node.tone))}
          style={{ width: `${pct}%` }}
        />
      </div>
    </div>
  );
}
