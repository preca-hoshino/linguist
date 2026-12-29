import { useState } from "react";
import { useTranslation } from "react-i18next";
import { LogOut, ShieldCheck } from "lucide-react";
import { useAuth } from "@/context/auth-provider";
import { SignOutDialog } from "@/components/sign-out-dialog";
import { Avatar, AvatarFallback, AvatarImage } from "@/components/ui/avatar";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from "@/components/ui/card";
import { ContentSection } from "../components/content-section";

export function AccountSettings() {
  const { t, i18n } = useTranslation();
  const { user, expiresAt } = useAuth();
  const [signOutOpen, setSignOutOpen] = useState(false);

  const formattedExpiry = expiresAt
    ? new Date(expiresAt).toLocaleString(i18n.language, { hour12: false })
    : "—";

  return (
    <ContentSection title={t("settings.account.title")} desc={t("settings.account.desc")}>
      <div className="space-y-6">
        <Card>
          <CardHeader className="flex flex-row items-center justify-between space-y-0">
            <div className="flex items-center gap-3">
              <Avatar className="size-11">
                {user?.avatarUrl ? (
                  <AvatarImage src={user.avatarUrl} alt={user.displayName || t("common.admin")} />
                ) : null}
                <AvatarFallback className="text-sm font-semibold">
                  {(user?.displayName || user?.subject || "LG").slice(0, 2).toUpperCase()}
                </AvatarFallback>
              </Avatar>
              <div>
                <CardTitle className="text-base">{t("settings.account.cardTitle")}</CardTitle>
                <CardDescription>{t("settings.account.cardDesc")}</CardDescription>
              </div>
            </div>
            <Badge variant="secondary" className="gap-1">
              <ShieldCheck className="size-3.5 text-emerald-600 dark:text-emerald-400" />
              {t("settings.account.authenticated")}
            </Badge>
          </CardHeader>
          <CardContent className="space-y-4">
            <dl className="grid grid-cols-1 gap-3 text-sm sm:grid-cols-2">
              <div className="rounded-lg border p-3">
                <dt className="text-xs text-muted-foreground">{t("settings.account.displayName")}</dt>
                <dd className="mt-1 font-medium">{user?.displayName || "—"}</dd>
              </div>
              <div className="rounded-lg border p-3">
                <dt className="text-xs text-muted-foreground">{t("settings.account.email")}</dt>
                <dd className="mt-1 font-medium">{user?.email || "—"}</dd>
              </div>
              <div className="rounded-lg border p-3 sm:col-span-2">
                <dt className="text-xs text-muted-foreground">Subject (LINGUIST_OIDC_ADMIN_SUB)</dt>
                <dd className="mono mt-1 text-xs break-all">{user?.subject || "—"}</dd>
              </div>
              <div className="rounded-lg border p-3 sm:col-span-2">
                <dt className="text-xs text-muted-foreground">{t("settings.account.expiresAt")}</dt>
                <dd className="mono mt-1 text-xs">{formattedExpiry}</dd>
              </div>
            </dl>

            <div className="flex justify-end pt-2">
              <Button
                variant="destructive"
                className="gap-2"
                onClick={() => {
                  setSignOutOpen(true);
                }}
              >
                <LogOut className="size-4" />
                {t("settings.account.signOutBtn")}
              </Button>
            </div>
          </CardContent>
        </Card>
      </div>

      <SignOutDialog open={signOutOpen} onOpenChange={setSignOutOpen} />
    </ContentSection>
  );
}
