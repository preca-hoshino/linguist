import { Link } from "react-router";
import { useTranslation } from "react-i18next";
import { LogOut, Palette, Settings, ShieldCheck, SlidersHorizontal } from "lucide-react";
import useDialogState from "@/hooks/use-dialog-state";
import { useAuth } from "@/context/auth-provider";
import { Avatar, AvatarFallback, AvatarImage } from "@/components/ui/avatar";
import { Button } from "@/components/ui/button";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuGroup,
  DropdownMenuItem,
  DropdownMenuLabel,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import { SignOutDialog } from "@/components/sign-out-dialog";

function userInitials(name: string): string {
  const trimmed = name.trim();
  if (!trimmed) return "LG";
  return trimmed.slice(0, 2).toUpperCase();
}

export function ProfileDropdown() {
  const { t } = useTranslation();
  const [open, setOpen] = useDialogState<boolean>(false);
  const { user } = useAuth();
  const displayName = user?.displayName || user?.subject || t("common.admin");
  const subtitle = user?.email || user?.subject || "OIDC Admin";

  return (
    <>
      <DropdownMenu modal={false}>
        <DropdownMenuTrigger asChild>
          <Button variant="ghost" className="relative h-8 w-8 rounded-full">
            <Avatar className="h-8 w-8">
              {user?.avatarUrl ? <AvatarImage src={user.avatarUrl} alt={displayName} /> : null}
              <AvatarFallback className="text-xs font-semibold">
                {userInitials(displayName)}
              </AvatarFallback>
            </Avatar>
          </Button>
        </DropdownMenuTrigger>
        <DropdownMenuContent className="w-56" align="end" forceMount>
          <DropdownMenuLabel className="font-normal">
            <div className="flex flex-col gap-1">
              <p className="truncate text-sm leading-none font-medium">{displayName}</p>
              <p className="truncate text-xs leading-none text-muted-foreground">{subtitle}</p>
            </div>
          </DropdownMenuLabel>
          <DropdownMenuSeparator />
          <DropdownMenuGroup>
            <DropdownMenuItem asChild>
              <Link to="/settings">
                <Palette />
                {t("nav.items.appearance")}
              </Link>
            </DropdownMenuItem>
            <DropdownMenuItem asChild>
              <Link to="/settings/preferences">
                <SlidersHorizontal />
                {t("nav.items.preferences")}
              </Link>
            </DropdownMenuItem>
            <DropdownMenuItem asChild>
              <Link to="/settings/account">
                <ShieldCheck />
                {t("nav.items.account")}
              </Link>
            </DropdownMenuItem>
            <DropdownMenuItem asChild>
              <Link to="/settings/system">
                <Settings />
                {t("nav.items.systemStatus")}
              </Link>
            </DropdownMenuItem>
          </DropdownMenuGroup>
          <DropdownMenuSeparator />
          <DropdownMenuItem
            variant="destructive"
            onClick={() => {
              setOpen(true);
            }}
          >
            <LogOut />
            {t("auth.signOutButton")}
          </DropdownMenuItem>
        </DropdownMenuContent>
      </DropdownMenu>

      <SignOutDialog open={Boolean(open)} onOpenChange={(val) => { setOpen(val); }} />
    </>
  );
}
