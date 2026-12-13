import { useEffect, useRef } from "react";
import { toast } from "sonner";

/** Fires a deduplicated `toast.error` whenever `message` transitions to a non-empty error string. */
export function useErrorToast(title: string, message?: string | null): void {
  const prevRef = useRef<string | null>(null);

  useEffect(() => {
    const normalized = message?.trim() || null;
    if (!normalized) {
      prevRef.current = null;
      return;
    }
    const key = `${title}::${normalized}`;
    if (prevRef.current === key) return;
    prevRef.current = key;
    toast.error(title, { description: normalized });
  }, [title, message]);
}
