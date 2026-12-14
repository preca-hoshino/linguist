import { useState } from "react";
import { CalendarDays, X } from "lucide-react";
import { useTranslation } from "react-i18next";
import { enUS, ja, zhCN, zhTW } from "react-day-picker/locale";
import { getActiveLocale } from "@/i18n";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Calendar } from "@/components/ui/calendar";
import { Popover, PopoverContent, PopoverTrigger } from "@/components/ui/popover";
import { Separator } from "@/components/ui/separator";
import { formatLocalDate, parseLocalDate } from "../date-range";

interface DateRangeFilterProps {
  from: string;
  to: string;
  onChange: (from: string, to: string) => void;
}

export function DateRangeFilter({ from, to, onChange }: DateRangeFilterProps) {
  const { t } = useTranslation();
  const [side, setSide] = useState<"from" | "to">("from");
  const selected = parseLocalDate(side === "from" ? from : to);
  const other = parseLocalDate(side === "from" ? to : from);
  const label = from && to ? `${from} – ${to}` : from ? `${from} →` : to ? `← ${to}` : "";

  const activeLocale = getActiveLocale();
  const calendarLocale =
    activeLocale === "zh-TW"
      ? zhTW
      : activeLocale === "zh-CN"
        ? zhCN
        : activeLocale === "ja"
          ? ja
          : enUS;
  return (
    <Popover>
      <PopoverTrigger asChild>
        <Button variant="outline" size="sm" className="h-8 border-dashed">
          <CalendarDays className="size-3.5" />
          <span>{t("logs.dateRange.label")}</span>
          {label ? <><Separator orientation="vertical" className="mx-1 h-4" /><Badge variant="secondary" className="mono rounded-sm px-1 font-normal">{label}</Badge></> : null}
        </Button>
      </PopoverTrigger>
      <PopoverContent align="start" className="w-auto max-w-[calc(100vw-2rem)] p-0">
        <div className="flex gap-1 border-b p-2">
          {(["from", "to"] as const).map((key) => {
            const value = key === "from" ? from : to;
            return (
              <div key={key} className="flex min-w-0 flex-1 items-center rounded-md border">
                <Button
                  type="button"
                  variant={side === key ? "secondary" : "ghost"}
                  size="sm"
                  className="h-8 min-w-0 flex-1 justify-start gap-1 px-2 text-xs"
                  onClick={() => { setSide(key); }}
                >
                  <span className="text-muted-foreground">{t(`logs.dateRange.${key}`)}</span>
                  <span className="mono truncate">{value || "—"}</span>
                </Button>
                {value ? (
                  <Button
                    type="button"
                    variant="ghost"
                    size="icon"
                    className="size-7 shrink-0"
                    aria-label={t(`logs.dateRange.clear${key === "from" ? "From" : "To"}`)}
                    onClick={() => { onChange(key === "from" ? "" : from, key === "to" ? "" : to); }}
                  ><X className="size-3.5" /></Button>
                ) : null}
              </div>
            );
          })}
        </div>
        <Calendar
          key={`${side}:${selected?.getTime() ?? other?.getTime() ?? "today"}`}
          mode="single"
          selected={selected}
          defaultMonth={selected ?? other}
          locale={calendarLocale}
          disabled={other ? side === "from" ? { after: other } : { before: other } : undefined}
          onSelect={(day) => {
            if (side === "from") {
              onChange(day ? formatLocalDate(day) : "", to);
              if (day && !to) setSide("to");
            } else {
              onChange(from, day ? formatLocalDate(day) : "");
            }
          }}
        />
      </PopoverContent>
    </Popover>
  );
}
