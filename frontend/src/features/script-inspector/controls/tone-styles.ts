import type { UiTone } from "../types";

export function badgeToneClasses(tone: UiTone): string {
  switch (tone) {
    case "info":
      return "border-sky-500/35 bg-sky-500/10 text-sky-700 dark:text-sky-300";
    case "success":
      return "border-emerald-500/35 bg-emerald-500/10 text-emerald-700 dark:text-emerald-300";
    case "warning":
      return "border-amber-500/35 bg-amber-500/10 text-amber-700 dark:text-amber-300";
    case "danger":
      return "border-destructive/40 bg-destructive/10 text-destructive";
    default:
      return "border-border/80 bg-muted/60 text-muted-foreground";
  }
}

export function helpBoxToneClasses(tone: UiTone): string {
  switch (tone) {
    case "info":
      return "border-sky-500/30 bg-sky-500/8 text-sky-800 dark:text-sky-200";
    case "success":
      return "border-emerald-500/30 bg-emerald-500/8 text-emerald-800 dark:text-emerald-200";
    case "warning":
      return "border-amber-500/35 bg-amber-500/10 text-amber-800 dark:text-amber-200";
    case "danger":
      return "border-destructive/40 bg-destructive/8 text-destructive";
    default:
      return "border-border/80 bg-muted/40 text-muted-foreground";
  }
}

export function progressBarToneClasses(tone: UiTone): string {
  switch (tone) {
    case "success":
      return "bg-emerald-500";
    case "warning":
      return "bg-amber-500";
    case "danger":
      return "bg-destructive";
    case "info":
      return "bg-sky-500";
    default:
      return "bg-primary";
  }
}

export function controlWidthClass(width?: string): string {
  switch (width) {
    case "sm":
      return "w-28 shrink-0";
    case "md":
      return "w-44 shrink-0";
    case "lg":
      return "w-64 shrink-0";
    case "full":
      return "w-full";
    default:
      return "";
  }
}

export function controlSpanClass(span?: number): string {
  switch (span) {
    case 2:
      return "sm:col-span-2";
    case 3:
      return "sm:col-span-3";
    case 4:
      return "sm:col-span-4";
    default:
      return "";
  }
}
