import { Outlet } from "react-router";
import { useTranslation } from "react-i18next";
import { settingsLinks } from "./navigation";
import { Separator } from "@/components/ui/separator";
import { Header } from "@/components/layout/header";
import { Main } from "@/components/layout/main";
import { ProfileDropdown } from "@/components/profile-dropdown";
import { QuickConnectButton } from "@/components/quick-connect/quick-connect-button";
import { Search } from "@/components/search";
import { GithubLink } from "@/components/github-link";
import { RealtimeStatusBadge } from "@/components/realtime-status-badge";
import { LanguageSwitch } from "@/components/language-switch";
import { ThemeSwitch } from "@/components/theme-switch";
import { SidebarNav } from "./components/sidebar-nav";

export function SettingsPage() {
  const { t } = useTranslation();
  const sidebarNavItems = settingsLinks(t).map(({ title, url, icon: Icon }) => ({
    title, href: url, icon: <Icon className="size-4" />,
  }));
  return (
    <>
      <Header fixed>
        <Search className="me-auto" />
        <div className="flex items-center gap-2">
          <RealtimeStatusBadge />
          <QuickConnectButton />
          <GithubLink />
          <LanguageSwitch />
          <ThemeSwitch />
          <ProfileDropdown />
        </div>
      </Header>

      <Main fixed>
        <div className="space-y-0.5">
          <h1 className="text-2xl font-bold tracking-tight md:text-3xl">{t("settings.pageTitle")}</h1>
          <p className="text-sm text-muted-foreground">{t("settings.pageDesc")}</p>
        </div>
        <Separator className="my-4 lg:my-6" />
        <div className="flex flex-1 flex-col space-y-4 overflow-hidden lg:flex-row lg:space-y-0 lg:space-x-10">
          <aside className="top-0 lg:sticky lg:w-1/5">
            <SidebarNav items={sidebarNavItems} />
          </aside>
          <div className="flex min-h-0 min-w-0 flex-1 overflow-y-hidden p-1">
            <Outlet />
          </div>
        </div>
      </Main>
    </>
  );
}
