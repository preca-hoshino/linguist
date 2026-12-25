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
          variant="ghost"
          size="icon"
          className="rounded-full"
          aria-label={t("quickConnect.trigger")}
          onClick={() => {
            openQuickConnect();
          }}
        >
          <Zap className="size-[1.15rem]" />
          <span className="sr-only">{t("quickConnect.trigger")}</span>
        </Button>
      </TooltipTrigger>
      <TooltipContent>{t("quickConnect.triggerTooltip")}</TooltipContent>
    </Tooltip>
  );
}
