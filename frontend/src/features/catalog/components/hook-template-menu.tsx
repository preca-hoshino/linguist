import { useState } from "react";
import { useTranslation } from "react-i18next";
import { ChevronDown, FilePlus2, Sparkles } from "lucide-react";
import { cn } from "@/lib/utils";
import { Button } from "@/components/ui/button";
import {
  Command,
  CommandEmpty,
  CommandGroup,
  CommandInput,
  CommandItem,
  CommandList,
  CommandSeparator,
} from "@/components/ui/command";
import { Popover, PopoverContent, PopoverTrigger } from "@/components/ui/popover";
import { scriptHookIcon } from "../script-hook-icon";
import type { ScriptHookName } from "../script-hooks";

interface HookTemplateMenuProps {
  hooks: readonly ScriptHookName[];
  onSelect: (template: "default" | "blank" | ScriptHookName) => void;
  defaultLabel: string;
  blankLabel: string;
  searchPlaceholder: string;
  triggerTitle: string;
  triggerClassName?: string;
  align?: "start" | "end";
}

/** Searchable hook-template picker with icon + name + description rows. */
export function HookTemplateMenu({
  hooks,
  onSelect,
  defaultLabel,
  blankLabel,
  searchPlaceholder,
  triggerTitle,
  triggerClassName,
  align = "end",
}: HookTemplateMenuProps) {
  const { t } = useTranslation();
  const [open, setOpen] = useState(false);

  const choose = (template: "default" | "blank" | ScriptHookName) => {
    setOpen(false);
    onSelect(template);
  };

  return (
    <Popover open={open} onOpenChange={setOpen} modal={false}>
      <PopoverTrigger asChild>
        <Button
          type="button"
          variant="ghost"
          size="icon"
          className={cn("h-7 w-5", triggerClassName)}
          title={triggerTitle}
          aria-label={triggerTitle}
        >
          <ChevronDown className="size-3" />
        </Button>
      </PopoverTrigger>
      <PopoverContent
        align={align}
        sideOffset={6}
        className="z-[70] w-80 max-w-[calc(100vw-2rem)] overflow-hidden rounded-xl p-0 shadow-lg"
      >
        <Command>
          <CommandInput placeholder={searchPlaceholder} className="text-xs" />
          <CommandList className="max-h-[340px]">
            <CommandEmpty className="py-6 text-xs text-muted-foreground">
              {t("table.noResults")}
            </CommandEmpty>
            <CommandGroup>
              <CommandItem
                value={`default ${defaultLabel}`}
                onSelect={() => { choose("default"); }}
                className="gap-2.5 px-2 py-2"
              >
                <Sparkles className="size-4 shrink-0 text-muted-foreground" />
                <span className="text-xs font-medium">{defaultLabel}</span>
              </CommandItem>
            </CommandGroup>
            <CommandSeparator />
            <CommandGroup>
              {hooks.map((hook) => {
                const Icon = scriptHookIcon(hook);
                const desc = t(`catalogExtras.scriptHooks.${hook}`);
                return (
                  <CommandItem
                    key={hook}
                    value={`${hook} ${desc}`}
                    onSelect={() => { choose(hook); }}
                    className="gap-2.5 px-2 py-2"
                  >
                    <Icon className="size-4 shrink-0 text-muted-foreground" />
                    <div className="flex min-w-0 flex-1 flex-col">
                      <span className="mono truncate text-xs font-medium text-foreground">{hook}</span>
                      <span className="truncate text-[11px] text-muted-foreground">{desc}</span>
                    </div>
                  </CommandItem>
                );
              })}
            </CommandGroup>
            <CommandSeparator />
            <CommandGroup>
              <CommandItem
                value={`blank ${blankLabel}`}
                onSelect={() => { choose("blank"); }}
                className="gap-2.5 px-2 py-2"
              >
                <FilePlus2 className="size-4 shrink-0 text-muted-foreground" />
                <span className="text-xs font-medium">{blankLabel}</span>
              </CommandItem>
            </CommandGroup>
          </CommandList>
        </Command>
      </PopoverContent>
    </Popover>
  );
}
