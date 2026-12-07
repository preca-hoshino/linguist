import { LobeIcon } from "@/components/lobe-icon";

interface RankedModelInfoProps {
  modelIcon: string;
  modelName: string;
  modelSlug?: string;
  modelId: string;
  providerIcon: string;
}

export function RankedModelInfo({
  modelIcon,
  modelName,
  modelSlug,
  modelId,
  providerIcon,
}: RankedModelInfoProps) {
  const upstreamId = modelSlug || modelId;

  return (
    <div className="flex min-w-0 items-center gap-3">
      <div className="flex size-9 shrink-0 items-center justify-center rounded-lg border bg-background shadow-xs">
        <LobeIcon slug={modelIcon || providerIcon} label={modelName} size={20} />
      </div>

      <div className="flex min-w-0 flex-col justify-center gap-0.5">
        <div className="truncate text-sm font-semibold text-foreground" title={modelName}>
          {modelName}
        </div>
        <div
          className="mono truncate text-[11px] text-muted-foreground"
          title={upstreamId}
        >
          {upstreamId}
        </div>
      </div>
    </div>
  );
}
