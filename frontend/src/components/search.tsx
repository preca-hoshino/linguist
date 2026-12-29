import { Search as SearchIcon } from "lucide-react";
import { useTranslation } from "react-i18next";
import { cn } from "@/lib/utils";
import { useSearch } from "@/context/search-provider";
import { Button } from "@/components/ui/button";

interface SearchProps {
  className?: string;
  placeholder?: string;
}

export function Search({ className = "", placeholder }: SearchProps) {
  const { t } = useTranslation();
  const { setOpen } = useSearch();
  const resolvedPlaceholder = placeholder ?? t("search.placeholder");

  return (
    <Button
      variant="outline"
      className={cn(
        "group relative h-8 w-8 min-w-0 flex-none justify-center rounded-md bg-muted px-0 text-sm font-normal text-muted-foreground shadow-none hover:bg-accent sm:w-44 sm:max-w-60 sm:flex-1 sm:shrink sm:justify-start sm:px-3 lg:pe-12",
        className,
      )}
      aria-label={resolvedPlaceholder}
      onClick={() => {
        setOpen(true);
      }}
    >
      <SearchIcon aria-hidden="true" className="absolute start-2.5 top-1/2 -translate-y-1/2 size-3.5" />
      <span className="ms-5 hidden truncate sm:inline">{resolvedPlaceholder}</span>
      <kbd className="pointer-events-none absolute end-1.5 top-1/2 -translate-y-1/2 hidden h-5 items-center gap-0.5 rounded border border-input bg-background px-1.5 font-mono text-[10px] font-medium select-none group-hover:bg-accent lg:flex">
        <span className="text-xs">⌘</span>K
      </kbd>
    </Button>
  );
}
