import { Layers } from "lucide-react";
import { useTranslation } from "react-i18next";
import { MODEL_TYPE_LIST, MODEL_TYPE_META } from "@/features/catalog/model-types";
import type { ModelType } from "@/features/catalog/types";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { cn } from "@/lib/utils";

interface ModelTypeFilterSelectProps {
  value: ModelType | "";
  onChange: (next: ModelType | "") => void;
  className?: string;
}

export function ModelTypeFilterSelect({
  value,
  onChange,
  className,
}: ModelTypeFilterSelectProps) {
  const { t } = useTranslation();

  return (
    <Select
      value={value || "all"}
      onValueChange={(next) => {
        onChange(next === "all" ? "" : (next as ModelType));
      }}
    >
      <SelectTrigger
        size="sm"
        className={cn("h-8 w-[128px] text-xs", className)}
        aria-label={t("catalog.columns.modelType")}
      >
        <SelectValue />
      </SelectTrigger>
      <SelectContent align="end">
        <SelectItem value="all" className="text-xs">
          <span className="inline-flex items-center gap-1.5">
            <Layers className="size-3.5 shrink-0 text-muted-foreground" />
            <span>{t("catalogExtras.modelTypes.all")}</span>
          </span>
        </SelectItem>
        {MODEL_TYPE_LIST.map((mt) => {
          const meta = MODEL_TYPE_META[mt];
          const Icon = meta.icon;
          return (
            <SelectItem key={mt} value={mt} className="text-xs">
              <span className="inline-flex items-center gap-1.5">
                <Icon className={cn("size-3.5 shrink-0", meta.textClass)} />
                <span>{t(`catalogExtras.modelTypes.labels.${mt}` as never)}</span>
              </span>
            </SelectItem>
          );
        })}
      </SelectContent>
    </Select>
  );
}
