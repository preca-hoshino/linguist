import type { TFunction } from "i18next";
import { HeartPulse, Palette, Plug, ServerCog, ShieldCheck, SlidersHorizontal } from "lucide-react";

export function settingsLinks(t: TFunction) {
  return [
    { title: t("nav.items.appearance"), url: "/settings", icon: Palette },
    { title: t("nav.items.preferences"), url: "/settings/preferences", icon: SlidersHorizontal },
    { title: t("nav.items.health"), url: "/settings/health", icon: HeartPulse },
    { title: t("nav.items.mcpSettings"), url: "/settings/mcp", icon: Plug },
    { title: t("nav.items.account"), url: "/settings/account", icon: ShieldCheck },
    { title: t("nav.items.systemStatus"), url: "/settings/system", icon: ServerCog },
  ];
}
