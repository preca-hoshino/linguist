import { useState } from "react";
import { useTranslation } from "react-i18next";
import { useAuth } from "@/context/auth-provider";
import { ConfirmDialog } from "@/components/confirm-dialog";

interface SignOutDialogProps {
  open: boolean;
  onOpenChange: (open: boolean) => void;
}

export function SignOutDialog({ open, onOpenChange }: SignOutDialogProps) {
  const { t } = useTranslation();
  const { logout } = useAuth();
  const [loading, setLoading] = useState(false);

  const handleSignOut = () => {
    setLoading(true);
    void logout().finally(() => {
      setLoading(false);
      onOpenChange(false);
    });
  };

  return (
    <ConfirmDialog
      open={open}
      onOpenChange={onOpenChange}
      title={t("auth.signOutTitle")}
      desc={t("auth.signOutDesc")}
      confirmText={t("auth.signOutConfirm")}
      destructive
      isLoading={loading}
      handleConfirm={handleSignOut}
      className="sm:max-w-sm"
    />
  );
}
