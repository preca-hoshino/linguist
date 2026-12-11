import type { TFunction } from "i18next";
import {
  Activity,
  Bot,
  Boxes,
  FolderKanban,
  GitBranch,
  LayoutDashboard,
  Palette,
  ScrollText,
  Server,
  ServerCog,
  FileCode2,
  Settings,
  ShieldCheck,
  SlidersHorizontal,
} from "lucide-react";
import type { NavGroupData } from "../types";

export function getSidebarData(t: TFunction): { navGroups: NavGroupData[] } {
  return {
    navGroups: [
      {
        id: "core",
        items: [
          {
            title: t("nav.items.overview"),
            url: "/",
            icon: LayoutDashboard,
          },
          {
            title: t("nav.items.monitoring"),
            icon: Activity,
            items: [
              { title: t("nav.items.usage"), url: "/data?tab=usage" },
              { title: t("nav.items.performance"), url: "/data?tab=performance" },
              { title: t("nav.items.routing"), url: "/data?tab=routing" },
              { title: t("nav.items.errors"), url: "/data?tab=errors" },
              { title: t("nav.items.cost"), url: "/data?tab=cost" },
              { title: t("nav.items.runtime"), url: "/data?tab=runtime" },
            ],
          },
        ],
      },
      {
        id: "supply",
        title: t("nav.groups.supply"),
        items: [
          {
            title: t("nav.items.providers"),
            url: "/providers",
            icon: Server,
          },
          {
            title: t("nav.items.providerModels"),
            url: "/provider-models",
            icon: Bot,
          },
        ],
      },
      {
        id: "consumers",
        title: t("nav.groups.consumers"),
        items: [
          {
            title: t("nav.items.projects"),
            url: "/projects",
            icon: FolderKanban,
          },
          {
            title: t("nav.items.projectModels"),
            url: "/project-models",
            icon: Boxes,
          },
        ],
      },
      {
        id: "orchestration",
        title: t("nav.groups.orchestration"),
        items: [
          {
            title: t("nav.items.routes"),
            url: "/routes",
            icon: GitBranch,
          },
          {
            title: t("nav.items.logs"),
            url: "/model-logs",
            icon: ScrollText,
          },
          {
            title: t("nav.items.scriptLogs"),
            url: "/script-logs",
            icon: FileCode2,
          },
          {
            title: t("nav.items.settings"),
            icon: Settings,
            items: [
              { title: t("nav.items.appearance"), url: "/settings", icon: Palette },
              { title: t("nav.items.preferences"), url: "/settings/preferences", icon: SlidersHorizontal },
              { title: t("nav.items.account"), url: "/settings/account", icon: ShieldCheck },
              { title: t("nav.items.systemStatus"), url: "/settings/system", icon: ServerCog },
            ],
          },
        ],
      },
    ],
  };
}
