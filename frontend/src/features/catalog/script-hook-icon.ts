import { HeartPulse, CircleAlert, CircleCheck, Coins, FileCode2, GitBranch, Radio, ShieldCheck, Waves, Wrench } from "lucide-react";

/** Human-readable purpose of each entry point. */
export const SCRIPT_HOOK_DESCRIPTIONS: Record<string, { zh: string; en: string }> = {
  onIngress: { zh: "请求入口", en: "Request ingress" },
  onRoute: { zh: "路由选择", en: "Route selection" },
  onPrepareAttempt: { zh: "上游准备", en: "Upstream preparation" },
  onResponseHeaders: { zh: "响应头处理", en: "Response headers" },
  onResponse: { zh: "响应处理", en: "Response processing" },
  onStreamEvent: { zh: "流式事件", en: "Stream event" },
  onUpstreamError: { zh: "上游异常处理", en: "Upstream error" },
  onHealthCheck: { zh: "健康监测", en: "Health check" },
  onBilling: { zh: "自定义计价", en: "Billing" },
  onFinalize: { zh: "请求收尾", en: "Request finalization" },
};

/** Shared hook icon vocabulary for the editor and script logs. */
export function scriptHookIcon(hook: string | null) {
  switch (hook) {
    case "onIngress": return ShieldCheck;
    case "onRoute": return GitBranch;
    case "onPrepareAttempt": return Wrench;
    case "onResponseHeaders": return FileCode2;
    case "onResponse": return Waves;
    case "onStreamEvent": return Radio;
    case "onUpstreamError": return CircleAlert;
    case "onHealthCheck": return HeartPulse;
    case "onBilling": return Coins;
    case "onFinalize": return CircleCheck;
    default: return FileCode2;
  }
}
