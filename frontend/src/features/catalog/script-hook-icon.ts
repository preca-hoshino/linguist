import {
  CircleAlert,
  CircleCheck,
  ClipboardCheck,
  Coins,
  FileCode2,
  GitBranch,
  GitCompareArrows,
  HeartPulse,
  ListFilter,
  Power,
  PowerOff,
  Radio,
  RotateCcw,
  ShieldCheck,
  SlidersHorizontal,
  Waves,
  Wrench,
} from "lucide-react";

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
    case "onConfigMigrate":
      return GitCompareArrows;
    case "onValidate":
      return ClipboardCheck;
    case "onInspectorInit":
    case "onInspector":
      return SlidersHorizontal;
    case "onInspectorReset":
      return RotateCcw;
    case "onScriptEnable":
      return Power;
    case "onScriptDisable":
      return PowerOff;
    default: return FileCode2;
  }
}
