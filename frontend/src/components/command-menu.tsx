import { useCallback } from "react";
import { useTranslation } from "react-i18next";
import { useNavigate } from "react-router";
import { ArrowRight, Laptop, Moon, Play, Sun } from "lucide-react";
import { runWithThemeTransition } from "@/lib/view-transition";
import { useSearch } from "@/context/search-provider";
import { useTheme } from "@/context/theme-provider";
import { getSidebarData } from "@/components/layout/data/sidebar-data";
import {
  CommandDialog,
  CommandEmpty,
  CommandGroup,
  CommandInput,
  CommandItem,
  CommandList,
  CommandSeparator,
} from "@/components/ui/command";

export function CommandMenu() {
  const { t } = useTranslation();
  const navigate = useNavigate();
  const { setTheme } = useTheme();
  const { open, setOpen, setDryRunOpen } = useSearch();
  const sidebarData = getSidebarData(t);

  const runCommand = useCallback(
    (command: () => void) => {
      setOpen(false);
      command();
    },
    [setOpen],
  );

  return (
    <CommandDialog modal open={open} onOpenChange={setOpen} title={t("search.title")} description={t("search.description")}>
      <CommandInput placeholder={t("search.inputPlaceholder")} />
      <CommandList className="max-h-80">
        <CommandEmpty>{t("search.empty")}</CommandEmpty>
        <CommandGroup heading={t("search.quickTools")}>
          <CommandItem
            onSelect={() => {
              runCommand(() => {
                setDryRunOpen(true);
              });
            }}
          >
            <Play className="size-4 text-muted-foreground" />
            <span>{t("search.dryRun")}</span>
          </CommandItem>
        </CommandGroup>
        <CommandSeparator />
        {sidebarData.navGroups.map((group) => (
          <CommandGroup key={group.title} heading={group.title}>
            {group.items.map((navItem) => {
              if (!navItem.items) {
                return (
                  <CommandItem
                    key={navItem.url}
                    value={`${group.title} ${navItem.title} ${navItem.url}`}
                    onSelect={() => {
                      runCommand(() => {
                        void navigate(navItem.url);
                      });
                    }}
                  >
                    <ArrowRight className="size-3.5 text-muted-foreground" />
                    <span>{navItem.title}</span>
                  </CommandItem>
                );
              }
              return navItem.items.map((subItem) => (
                <CommandItem
                  key={subItem.url}
                  value={`${navItem.title} ${subItem.title} ${subItem.url}`}
                  onSelect={() => {
                    runCommand(() => {
                      void navigate(subItem.url);
                    });
                  }}
                >
                  <ArrowRight className="size-3.5 text-muted-foreground" />
                  <span>
                    {navItem.title} / {subItem.title}
                  </span>
                </CommandItem>
              ));
            })}
          </CommandGroup>
        ))}
        <CommandSeparator />
        <CommandGroup heading={t("search.themeSwitch")}>
          <CommandItem
            onSelect={() => {
              runCommand(() => {
                void runWithThemeTransition(() => {
                  setTheme("light");
                });
              });
            }}
          >
            <Sun className="size-4" />
            <span>{t("search.lightMode")}</span>
          </CommandItem>
          <CommandItem
            onSelect={() => {
              runCommand(() => {
                void runWithThemeTransition(() => {
                  setTheme("dark");
                });
              });
            }}
          >
            <Moon className="size-4" />
            <span>{t("search.darkMode")}</span>
          </CommandItem>
          <CommandItem
            onSelect={() => {
              runCommand(() => {
                void runWithThemeTransition(() => {
                  setTheme("system");
                });
              });
            }}
          >
            <Laptop className="size-4" />
            <span>{t("search.systemMode")}</span>
          </CommandItem>
        </CommandGroup>
      </CommandList>
    </CommandDialog>
  );
}
