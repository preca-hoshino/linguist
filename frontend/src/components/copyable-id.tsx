import { Check, Copy } from "lucide-react";
import { useCallback, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { toast } from "sonner";
import { cn } from "@/lib/utils";

interface CopyableIdProps {
  id: string;
  className?: string;
}

/** Renders an entity ID pill; clicking copies the full value and shows a toast. */
export function CopyableId({ id, className }: CopyableIdProps) {
  const { t } = useTranslation();
  const [copied, setCopied] = useState(false);
  const timerRef = useRef<number | null>(null);

  const handleCopy = useCallback(() => {
    void navigator.clipboard
      .writeText(id)
      .then(() => {
        setCopied(true);
        toast.success(t("detail.copiedId", { id }));
        if (timerRef.current !== null) {
          window.clearTimeout(timerRef.current);
        }
        timerRef.current = window.setTimeout(() => {
          setCopied(false);
          timerRef.current = null;
        }, 2000);
      })
      .catch(() => {
        toast.error(t("detail.copyFailed"));
      });
  }, [id, t]);

  return (
    <button
      type="button"
      title={t("detail.copyIdTitle", { id })}
      aria-label={t("detail.copyIdTitle", { id })}
      onClick={handleCopy}
      className={cn(
        "group mono inline-flex max-w-full items-center gap-1.5 rounded-full border border-border/40 bg-muted/40 px-2 py-0.5 text-xs text-muted-foreground transition-all hover:bg-muted hover:text-foreground",
        className,
      )}
    >
      <span className="truncate">{id}</span>
      {copied ? (
        <Check className="size-3 shrink-0 text-emerald-500" />
      ) : (
        <Copy className="size-3 shrink-0 opacity-60 transition-opacity group-hover:opacity-100" />
      )}
    </button>
  );
}
