import { LobeIcon } from "@/components/lobe-icon";

interface RankedModelInfoProps {
  modelIcon: string;
  modelName: string;
  providerIcon: string;
  providerName: string;
}

export function RankedModelInfo({
  modelIcon,
  modelName,
  providerIcon,
  providerName,
}: RankedModelInfoProps) {
  return (
    <div className="flex min-w-0 items-center gap-3">
      <div className="flex size-8 shrink-0 items-center justify-center rounded-lg border bg-background shadow-xs">
        <LobeIcon slug={modelIcon || providerIcon} label={modelName} size={18} />
      </div>

      <div className="flex min-w-0 flex-col justify-center gap-0.5">
        <div className="flex min-w-0 items-center gap-1.5">
          {providerIcon ? (
            <LobeIcon slug={providerIcon} label={providerName} size={12} />
          ) : null}
          <span className="truncate text-[11px] text-muted-foreground" title={providerName}>
            {providerName || "Unknown"}
          </span>
        </div>
        <div className="truncate text-sm font-semibold text-foreground" title={modelName}>
          {modelName}
        </div>
      </div>
    </div>
  );
}
