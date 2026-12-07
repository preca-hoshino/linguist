import { Link } from "react-router";
import { LobeIcon } from "@/components/lobe-icon";

interface RankedModelInfoProps {
  modelIcon: string;
  modelName: string;
  modelSlug?: string;
  modelId: string;
  providerIcon: string;
  to?: string;
}

export function RankedModelInfo({
  modelIcon,
  modelName,
  modelSlug,
  modelId,
  providerIcon,
  to,
}: RankedModelInfoProps) {
  const upstreamId = modelSlug || modelId;

  const content = (
    <>
      <div className="flex size-9 shrink-0 items-center justify-center rounded-lg border bg-background shadow-xs">
        <LobeIcon slug={modelIcon || providerIcon} label={modelName} size={20} />
      </div>

      <div className="flex min-w-0 flex-col justify-center gap-0.5">
        <div className="truncate text-sm font-semibold text-foreground" title={modelName}>
          {modelName}
        </div>
        <div className="mono truncate text-[11px] text-muted-foreground" title={upstreamId}>
          {upstreamId}
        </div>
      </div>
    </>
  );

  if (to) {
    return (
      <Link
        to={to}
        className="-mx-2 -my-1 inline-flex w-fit max-w-[calc(100%+1rem)] min-w-0 items-center gap-3 rounded-lg px-2 py-1 transition-colors hover:bg-muted/70 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
      >
        {content}
      </Link>
    );
  }

  return <div className="flex min-w-0 items-center gap-3">{content}</div>;
}
