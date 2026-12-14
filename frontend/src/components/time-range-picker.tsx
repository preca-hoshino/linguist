import { useMemo, useState } from "react";
import { CalendarDays, X } from "lucide-react";
import { useTranslation } from "react-i18next";
import { enUS, ja, zhCN, zhTW } from "react-day-picker/locale";
import { getActiveLocale } from "@/i18n";
import { formatLocalDate, parseLocalDate } from "@/lib/date-range";
import { cn } from "@/lib/utils";
import type { TimeRangeKey } from "@/features/monitoring/types";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Calendar } from "@/components/ui/calendar";
import { Popover, PopoverContent, PopoverTrigger } from "@/components/ui/popover";
import { Separator } from "@/components/ui/separator";
import { Tabs, TabsList, TabsTrigger } from "@/components/ui/tabs";

const PRESET_KEYS: TimeRangeKey[] = ["1h", "6h", "24h", "7d", "30d", "90d"];

interface TimeRangePickerProps {
  mode: "preset" | "custom";
  preset: TimeRangeKey;
  from: string;
  to: string;
  onPresetChange: (preset: TimeRangeKey) => void;
  onCustomChange: (from: string, to: string) => void;
  onResetCustom: () => void;
}

export function TimeRangePicker({
  mode,
  preset,
  from,
  to,
  onPresetChange,
  onCustomChange,
  onResetCustom,
}: TimeRangePickerProps) {
  const { t } = useTranslation();
  const activeLocale = getActiveLocale();
  const calendarLocale =
    activeLocale === "zh-TW"
      ? zhTW
      : activeLocale === "zh-CN"
        ? zhCN
        : activeLocale === "ja"
          ? ja
          : enUS;
  const [open, setOpen] = useState(false);
  const [side, setSide] = useState<"from" | "to">("from");

  const today = useMemo(() => {
    const d = new Date();
    d.setHours(0, 0, 0, 0);
    return d;
  }, []);

  const selected = parseLocalDate(side === "from" ? from : to);
  const other = parseLocalDate(side === "from" ? to : from);
  const isCustom = mode === "custom" && Boolean(from || to);

  const label =
    from && to
      ? from === to
        ? from
        : `${from} – ${to}`
      : from
        ? `${from} →`
        : to
          ? `← ${to}`
          : "";

  return (
    <div className="flex flex-wrap items-center gap-2">
      <Tabs
        value={isCustom ? "" : preset}
        onValueChange={(v) => {
          if (v) onPresetChange(v as TimeRangeKey);
        }}
      >
        <TabsList className="h-8">
          {PRESET_KEYS.map((key) => (
            <TabsTrigger key={key} value={key} className="px-2.5 text-xs">
              {t(`monitoring.ranges.${key}`)}
            </TabsTrigger>
          ))}
        </TabsList>
      </Tabs>

      <Popover open={open} onOpenChange={setOpen}>
        <PopoverTrigger asChild>
          <Button
            type="button"
            variant={isCustom ? "secondary" : "outline"}
            size="sm"
            className={cn(
              "h-8 gap-1.5 text-xs",
              !isCustom && "border-dashed text-muted-foreground hover:text-foreground",
            )}
          >
            <CalendarDays className="size-3.5" />
            <span>{t("monitoring.dateRange.trigger")}</span>
            {isCustom && label ? (
              <>
                <Separator orientation="vertical" className="mx-0.5 h-3.5" />
                <Badge variant="outline" className="mono rounded-sm bg-background/80 px-1.5 font-normal">
                  {label}
                </Badge>
              </>
            ) : null}
          </Button>
        </PopoverTrigger>
        <PopoverContent align="end" className="w-auto max-w-[calc(100vw-2rem)] p-0">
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
                    onClick={() => {
                      setSide(key);
                    }}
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
                      onClick={() => {
                        const nextFrom = key === "from" ? "" : from;
                        const nextTo = key === "to" ? "" : to;
                        if (!nextFrom && !nextTo) {
                          onResetCustom();
                        } else {
                          onCustomChange(nextFrom, nextTo);
                        }
                      }}
                    >
                      <X className="size-3.5" />
                    </Button>
                  ) : null}
                </div>
              );
            })}
          </div>
          <Calendar
            key={`${side}:${selected?.getTime() ?? other?.getTime() ?? "today"}`}
            mode="single"
            selected={selected}
            defaultMonth={selected ?? other ?? today}
            locale={calendarLocale}
            disabled={
              other
                ? side === "from"
                  ? [{ after: other }, { after: today }]
                  : [{ before: other }, { after: today }]
                : { after: today }
            }
            onSelect={(day) => {
              if (!day) return;
              const formatted = formatLocalDate(day);
              if (side === "from") {
                const nextTo = to && formatted > to ? formatted : to;
                onCustomChange(formatted, nextTo);
                setSide("to");
              } else {
                const nextFrom = from && formatted >= from ? from : formatted;
                onCustomChange(nextFrom, formatted);
              }
            }}
          />
          {isCustom ? (
            <div className="flex items-center justify-between border-t px-3 py-2 text-xs">
              <span className="text-muted-foreground">{t("monitoring.dateRange.hint")}</span>
              <Button
                type="button"
                variant="ghost"
                size="sm"
                className="h-7 px-2 text-xs"
                onClick={() => {
                  onResetCustom();
                  setOpen(false);
                }}
              >
                {t("monitoring.dateRange.backToPreset")}
              </Button>
            </div>
          ) : null}
        </PopoverContent>
      </Popover>
    </div>
  );
}
