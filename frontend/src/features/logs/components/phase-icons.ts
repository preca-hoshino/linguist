import { ArrowDownLeft, CircleCheck, CircleX, LoaderCircle, Radio, Send } from "lucide-react";

export const PHASE_ICONS = {
  received: { Icon: ArrowDownLeft, className: "text-sky-600 dark:text-sky-400 animate-pulse" },
  sending: { Icon: Send, className: "text-violet-600 dark:text-violet-400 animate-pulse" },
  waiting: { Icon: LoaderCircle, className: "text-amber-600 dark:text-amber-400 animate-spin" },
  transferring: { Icon: Radio, className: "text-blue-600 dark:text-blue-400 animate-pulse" },
  completed: { Icon: CircleCheck, className: "text-emerald-600 dark:text-emerald-400" },
  failed: { Icon: CircleX, className: "text-destructive" },
};
