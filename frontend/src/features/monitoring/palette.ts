import { useMemo } from "react";
import { useTheme } from "@/context/theme-provider";

export type MonitoringColorToken =
  | "blue"
  | "teal"
  | "indigo"
  | "amber"
  | "emerald"
  | "rose"
  | "violet"
  | "sky"
  | "pink"
  | "neutral";

interface ThemeColorPair {
  light: string;
  dark: string;
}

const TOKEN_PAIRS: Record<MonitoringColorToken, ThemeColorPair> = {
  blue: { light: "oklch(0.55 0.19 258)", dark: "oklch(0.68 0.18 258)" },
  teal: { light: "oklch(0.58 0.13 185)", dark: "oklch(0.70 0.14 180)" },
  indigo: { light: "oklch(0.53 0.20 278)", dark: "oklch(0.67 0.20 275)" },
  amber: { light: "oklch(0.68 0.17 75)", dark: "oklch(0.77 0.16 78)" },
  emerald: { light: "oklch(0.58 0.16 155)", dark: "oklch(0.70 0.16 158)" },
  rose: { light: "oklch(0.58 0.21 22)", dark: "oklch(0.68 0.19 22)" },
  violet: { light: "oklch(0.56 0.20 302)", dark: "oklch(0.69 0.19 302)" },
  sky: { light: "oklch(0.60 0.15 225)", dark: "oklch(0.72 0.14 222)" },
  pink: { light: "oklch(0.59 0.20 350)", dark: "oklch(0.70 0.18 350)" },
  neutral: { light: "oklch(0.62 0.02 255)", dark: "oklch(0.58 0.02 255)" },
};

const ENTITY_PALETTE: ThemeColorPair[] = [
  TOKEN_PAIRS.blue,
  TOKEN_PAIRS.teal,
  TOKEN_PAIRS.indigo,
  TOKEN_PAIRS.amber,
  TOKEN_PAIRS.pink,
  TOKEN_PAIRS.sky,
  TOKEN_PAIRS.emerald,
  TOKEN_PAIRS.violet,
  TOKEN_PAIRS.rose,
  { light: "oklch(0.60 0.13 205)", dark: "oklch(0.72 0.13 205)" },
];

function hashKey(key: string): number {
  let hash = 2166136261;
  for (let i = 0; i < key.length; i += 1) {
    hash ^= key.charCodeAt(i);
    hash = Math.imul(hash, 16777619);
  }
  return Math.abs(hash);
}

export function resolveTokenColor(
  token: MonitoringColorToken,
  mode: "light" | "dark",
): string {
  return TOKEN_PAIRS[token][mode];
}

export function resolveEntityColor(key: string, mode: "light" | "dark"): string {
  if (key === "__other__" || key === "其他" || key === "Other") {
    return TOKEN_PAIRS.neutral[mode];
  }
  const pair = ENTITY_PALETTE[hashKey(key) % ENTITY_PALETTE.length] ?? TOKEN_PAIRS.blue;
  return pair[mode];
}

export function useMonitoringColors() {
  const { resolvedTheme } = useTheme();
  const mode: "light" | "dark" = resolvedTheme === "dark" ? "dark" : "light";

  return useMemo(
    () => ({
      mode,
      token: (t: MonitoringColorToken) => resolveTokenColor(t, mode),
      entity: (key: string) => resolveEntityColor(key, mode),
      successRateColor: (pct: number) =>
        pct >= 98
          ? resolveTokenColor("emerald", mode)
          : pct >= 90
            ? resolveTokenColor("amber", mode)
            : resolveTokenColor("rose", mode),
    }),
    [mode],
  );
}
