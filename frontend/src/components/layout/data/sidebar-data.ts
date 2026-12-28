import { settingsLinks } from "@/features/settings/navigation";
import type { TFunction } from "i18next";
import {
  Activity,
  Bot,
  Boxes,
  Cpu,
  FileCode2,
  FolderKanban,
  GitBranch,
  LayoutDashboard,
  Plug,
  ScrollText,
  Server,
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
            icon: Activity,
            items: [
              {
                title: t("monitoring.scopes.core"),
                url: "/data?scope=core",
                icon: Cpu,
              },
              {
                title: t("monitoring.scopes.model"),
                url: "/data?scope=model",
                icon: Bot,
              },
              {
                title: t("monitoring.scopes.mcp"),
                url: "/data?scope=mcp",
                icon: Plug,
              },
            ],
          },
        ],
      },
      {
        id: "model-gateway",
        title: t("nav.groups.modelGateway"),
        items: [
          {
            title: t("nav.items.supplySide"),
            icon: Server,
            items: [
              {
                title: t("nav.items.providers"),
                url: "/model-providers",
                icon: Server,
              },
              {
                title: t("nav.items.providerModels"),
                url: "/model-provider-models",
                icon: Bot,
              },
            ],
          },
          {
            title: t("nav.items.callerSide"),
            icon: FolderKanban,
            items: [
              {
                title: t("nav.items.projects"),
                url: "/model-projects",
                icon: FolderKanban,
              },
              {
                title: t("nav.items.projectModels"),
                url: "/model-project-models",
                icon: Boxes,
              },
            ],
          },
          {
            title: t("nav.items.routes"),
            url: "/model-routes",
            icon: GitBranch,
          },
          {
            title: t("nav.items.logs"),
            url: "/model-logs",
            icon: ScrollText,
          },
        ],
      },
      {
        id: "mcp-gateway",
        title: t("nav.groups.mcpGateway"),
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
          {
            title: t("nav.items.mcpRoutes"),
            url: "/mcp-routes",
            icon: GitBranch,
          },
          {
            title: t("nav.items.mcpLogs"),
            url: "/mcp-logs",
            icon: ScrollText,
          },
        ],
      },
      {
        id: "system",
        title: t("nav.groups.system"),
        items: [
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
