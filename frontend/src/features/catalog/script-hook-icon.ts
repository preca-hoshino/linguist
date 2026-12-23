import { HeartPulse, CircleAlert, CircleCheck, Coins, FileCode2, GitBranch, ListFilter, Radio, ShieldCheck, SlidersHorizontal, Waves, Wrench } from "lucide-react";

/** Shared hook icon vocabulary for the editor and script logs. */
export function scriptHookIcon(hook: string | null) {
  switch (hook) {
    case "onIngress":
    case "onMcpIngress":
      return ShieldCheck;
    case "onRoute":
    case "onMcpRoute":
      return GitBranch;
    case "onMcpListTools":
      return ListFilter;
    case "onPrepareAttempt":
    case "onMcpPrepareAttempt":
      return Wrench;
    case "onResponseHeaders": return FileCode2;
    case "onResponse":
    case "onMcpResponse":
      return Waves;
    case "onStreamEvent":
    case "onMcpStreamEvent":
      return Radio;
    case "onUpstreamError":
    case "onMcpUpstreamError":
      return CircleAlert;
    case "onHealthCheck":
    case "onMcpHealthCheck":
      return HeartPulse;
    case "onBilling":
    case "onMcpBilling":
      return Coins;
    case "onFinalize":
    case "onMcpFinalize":
      return CircleCheck;
    case "onInspector":
      return SlidersHorizontal;
    default: return FileCode2;
  }
}
