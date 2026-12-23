import { useTranslation } from "react-i18next";
import { Zap } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip";
import { useQuickConnect } from "./quick-connect-context";

export function QuickConnectButton() {
  const { t } = useTranslation();
  const { openQuickConnect } = useQuickConnect();

  return (
    <Tooltip>
      <TooltipTrigger asChild>
        <Button
          type="button"
          variant="outline"
          size="sm"
          className="h-8 gap-1.5 px-2.5 text-xs font-medium"
          aria-label={t("quickConnect.trigger")}
          onClick={() => {
            openQuickConnect();
          }}
        >
          <Zap className="size-3.5 text-primary" />
          <span className="hidden lg:inline">{t("quickConnect.trigger")}</span>
        </Button>
      </TooltipTrigger>
      <TooltipContent>{t("quickConnect.triggerTooltip")}</TooltipContent>
    </Tooltip>
  );
}
