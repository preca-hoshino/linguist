import { Check, Languages } from "lucide-react";
import { useTranslation } from "react-i18next";
import { getActiveLocale, setAppLocale, type AppLocale } from "@/i18n";
import { cn } from "@/lib/utils";
import { Button } from "@/components/ui/button";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";

const LOCALES: ReadonlyArray<{
  code: AppLocale;
  flag: string;
  labelKey: "language.zhCN" | "language.zhTW" | "language.en" | "language.ja";
}> = [
  { code: "zh-CN", flag: "🇨🇳", labelKey: "language.zhCN" },
  { code: "zh-TW", flag: "🇹🇼", labelKey: "language.zhTW" },
  { code: "en", flag: "🇺🇸", labelKey: "language.en" },
  { code: "ja", flag: "🇯🇵", labelKey: "language.ja" },
];

export function LanguageSwitch() {
  const { t } = useTranslation();
  const activeLocale = getActiveLocale();
  const activeItem = LOCALES.find((item) => item.code === activeLocale) ?? LOCALES[0];

  return (
    <DropdownMenu modal={false}>
      <DropdownMenuTrigger asChild>
        <Button
          variant="ghost"
          size="icon"
          className="rounded-full"
          aria-label={t("language.toggleAria")}
          title={activeItem ? t(activeItem.labelKey) : t("language.toggleAria")}
        >
          {activeItem ? (
            <span className="text-[1.1rem] leading-none select-none" aria-hidden="true">
              {activeItem.flag}
            </span>
          ) : (
            <Languages className="size-[1.15rem]" />
          )}
          <span className="sr-only">{t("language.toggleAria")}</span>
        </Button>
      </DropdownMenuTrigger>
      <DropdownMenuContent align="end" className="min-w-40">
        {LOCALES.map((item) => (
          <DropdownMenuItem
            key={item.code}
            className="gap-2.5"
            onClick={() => {
              void setAppLocale(item.code);
            }}
          >
            <span className="text-base leading-none select-none" aria-hidden="true">
              {item.flag}
            </span>
            <span>{t(item.labelKey)}</span>
            <Check className={cn("ms-auto size-4", activeLocale !== item.code && "hidden")} />
          </DropdownMenuItem>
        ))}
      </DropdownMenuContent>
    </DropdownMenu>
  );
}
