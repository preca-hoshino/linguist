import { RotateCcw, Settings2 } from "lucide-react";
import { useTranslation } from "react-i18next";
import { cn } from "@/lib/utils";
import { runWithThemeTransition } from "@/lib/view-transition";
import { useLayout, type Collapsible, type Variant } from "@/context/layout-provider";
import { useTheme, type Theme } from "@/context/theme-provider";
import { Button } from "@/components/ui/button";
import { Label } from "@/components/ui/label";
import { RadioGroup, RadioGroupItem } from "@/components/ui/radio-group";
import {
  Sheet,
  SheetContent,
  SheetDescription,
  SheetFooter,
  SheetHeader,
  SheetTitle,
  SheetTrigger,
} from "@/components/ui/sheet";
import { useSidebar } from "@/components/ui/sidebar";

export function ConfigDrawer() {
  const { t } = useTranslation();
  const { setOpen } = useSidebar();
  const { resetTheme, theme, setTheme } = useTheme();
  const { resetLayout, variant, setVariant, collapsible, setCollapsible } = useLayout();

  const handleReset = () => {
    setOpen(true);
    resetTheme();
    resetLayout();
  };

  return (
    <Sheet>
      <SheetTrigger asChild>
        <Button
          size="icon"
          variant="ghost"
          aria-label={t("configDrawer.openAria")}
          className="rounded-full"
        >
          <Settings2 aria-hidden="true" className="size-4" />
        </Button>
      </SheetTrigger>
      <SheetContent className="flex flex-col">
        <SheetHeader className="border-b pb-3 text-start">
          <SheetTitle>{t("configDrawer.title")}</SheetTitle>
          <SheetDescription>{t("configDrawer.description")}</SheetDescription>
        </SheetHeader>
        <div className="flex-1 space-y-6 overflow-y-auto px-4 py-4">
          <div className="space-y-2.5">
            <Label className="text-xs font-semibold text-muted-foreground">{t("configDrawer.themeMode")}</Label>
            <RadioGroup
              value={theme}
              onValueChange={(v) => {
                void runWithThemeTransition(() => {
                  setTheme(v as Theme);
                });
              }}
              className="grid grid-cols-3 gap-2"
            >
              {(
                [
                  ["system", t("theme.system")],
                  ["light", t("theme.light")],
                  ["dark", t("theme.dark")],
                ] as const
              ).map(([value, label]) => (
                <label
                  key={value}
                  className={cn(
                    "flex cursor-pointer items-center justify-center rounded-md border px-2 py-2 text-xs font-medium transition-colors",
                    theme === value
                      ? "border-primary bg-primary/5 text-foreground"
                      : "border-border text-muted-foreground hover:bg-muted/50",
                  )}
                >
                  <RadioGroupItem value={value} className="sr-only" />
                  {label}
                </label>
              ))}
            </RadioGroup>
          </div>

          <div className="space-y-2.5 max-md:hidden">
            <Label className="text-xs font-semibold text-muted-foreground">
              {t("configDrawer.sidebarStyle")}
            </Label>
            <RadioGroup
              value={variant}
              onValueChange={(v) => {
                setVariant(v as Variant);
              }}
              className="grid grid-cols-3 gap-2"
            >
              {(
                [
                  ["inset", t("configDrawer.sidebarInset")],
                  ["floating", t("configDrawer.sidebarFloating")],
                  ["sidebar", t("configDrawer.sidebarStandard")],
                ] as const
              ).map(([value, label]) => (
                <label
                  key={value}
                  className={cn(
                    "flex cursor-pointer items-center justify-center rounded-md border px-2 py-2 text-xs font-medium transition-colors",
                    variant === value
                      ? "border-primary bg-primary/5 text-foreground"
                      : "border-border text-muted-foreground hover:bg-muted/50",
                  )}
                >
                  <RadioGroupItem value={value} className="sr-only" />
                  {label}
                </label>
              ))}
            </RadioGroup>
          </div>

          <div className="space-y-2.5 max-md:hidden">
            <Label className="text-xs font-semibold text-muted-foreground">
              {t("configDrawer.collapseMode")}
            </Label>
            <RadioGroup
              value={collapsible}
              onValueChange={(v) => {
                setCollapsible(v as Collapsible);
              }}
              className="grid grid-cols-3 gap-2"
            >
              {(
                [
                  ["icon", t("configDrawer.collapseIcon")],
                  ["offcanvas", t("configDrawer.collapseOffcanvas")],
                  ["none", t("configDrawer.collapseNone")],
                ] as const
              ).map(([value, label]) => (
                <label
                  key={value}
                  className={cn(
                    "flex cursor-pointer items-center justify-center rounded-md border px-2 py-2 text-xs font-medium transition-colors",
                    collapsible === value
                      ? "border-primary bg-primary/5 text-foreground"
                      : "border-border text-muted-foreground hover:bg-muted/50",
                  )}
                >
                  <RadioGroupItem value={value} className="sr-only" />
                  {label}
                </label>
              ))}
            </RadioGroup>
          </div>
        </div>
        <SheetFooter className="border-t pt-3">
          <Button variant="outline" className="w-full gap-2" onClick={handleReset}>
            <RotateCcw className="size-3.5" />
            {t("configDrawer.resetAll")}
          </Button>
        </SheetFooter>
      </SheetContent>
    </Sheet>
  );
}
