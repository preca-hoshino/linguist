import { settingsLinks } from "@/features/settings/navigation";
import type { TFunction } from "i18next";
import {
  Activity,
  Bot,
  Boxes,
  FolderKanban,
  GitBranch,
  LayoutDashboard,
  Plug,
  ScrollText,
  Server,
  FileCode2,
  Settings,
  Webhook,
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
            url: "/data",
            icon: Activity,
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
        id: "mcp-gateway",
        title: t("nav.items.mcpGateway"),
        items: [
          {
            title: t("nav.items.mcpServers"),
            url: "/mcp-servers",
            icon: Plug,
          },
          {
            title: t("nav.items.mcpEndpoints"),
            url: "/mcp-endpoints",
            icon: Webhook,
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
            title: t("nav.items.mcpLogs"),
            url: "/mcp-logs",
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
            items: settingsLinks(t),
          },
        ],
      },
    ],
  };
}
