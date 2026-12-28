import type { ReactNode } from "react";
import { GithubLink } from "@/components/github-link";
import { LanguageSwitch } from "@/components/language-switch";
import { Header } from "@/components/layout/header";
import { Main } from "@/components/layout/main";
import { ProfileDropdown } from "@/components/profile-dropdown";
import { QuickConnectButton } from "@/components/quick-connect/quick-connect-button";
import { RealtimeStatusBadge } from "@/components/realtime-status-badge";
import { Search } from "@/components/search";
import { ThemeSwitch } from "@/components/theme-switch";

/** Top header shared by every detail page (same chrome as list pages). */
export function DetailPageHeader() {
  return (
    <Header fixed>
      <Search className="me-auto min-w-0" />
      <div className="flex items-center gap-2">
        <RealtimeStatusBadge />
        <QuickConnectButton />
        <GithubLink />
        <LanguageSwitch />
        <ThemeSwitch />
        <ProfileDropdown />
      </div>
    </Header>
  );
}

export function DetailPageLayout({ children }: { readonly children: ReactNode }) {
  return (
    <>
      <DetailPageHeader />
      <Main className="flex min-w-0 flex-1 flex-col gap-4 sm:gap-6">{children}</Main>
    </>
  );
}
