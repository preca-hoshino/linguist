import { ConfigDrawer } from "@/components/config-drawer";
import { GithubLink } from "@/components/github-link";
import { LanguageSwitch } from "@/components/language-switch";
import { ProfileDropdown } from "@/components/profile-dropdown";
import { ThemeSwitch } from "@/components/theme-switch";

export function HeaderActions() {
  return (
    <div className="flex items-center gap-1.5">
      <GithubLink />
      <LanguageSwitch />
      <ThemeSwitch />
      <ConfigDrawer />
      <ProfileDropdown />
    </div>
  );
}
