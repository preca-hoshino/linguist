import { ArrowDownLeft, CircleCheck, CircleX, LoaderCircle, Radio, Send } from "lucide-react";

export const PHASE_ICONS = {
  received: { Icon: ArrowDownLeft, className: "text-sky-500 animate-pulse" },
  sending: { Icon: Send, className: "text-violet-500 animate-pulse" },
  waiting: { Icon: LoaderCircle, className: "text-amber-500 animate-spin" },
  transferring: { Icon: Radio, className: "text-blue-500 animate-pulse" },
  completed: { Icon: CircleCheck, className: "text-emerald-500" },
  failed: { Icon: CircleX, className: "text-destructive" },
};
