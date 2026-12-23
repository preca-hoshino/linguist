import { i18n } from "@/i18n";
import type { CatalogResource, ScriptDraftItem, ScriptItem } from "./types";

export const MAX_SCRIPT_FILE_BYTES = 512 * 1024;

export type ScriptHookTemplateId =
  | "default"
  | "onIngress"
  | "onRoute"
  | "onPrepareAttempt"
  | "onResponse"
  | "onStreamEvent"
  | "onHealthCheck"
  | "onBilling"
  | "onInspector"
  | "blank";

const DEFAULT_HOOK_BY_RESOURCE: Record<CatalogResource, string> = {
  providers: "onPrepareAttempt",
  "provider-models": "onPrepareAttempt",
  projects: "onIngress",
  "project-models": "onIngress",
  routes: "onRoute",
};

export function createScriptTemplate(
  resource: CatalogResource,
  template: ScriptHookTemplateId = "default",
): string {
  const hook = template === "default" ? DEFAULT_HOOK_BY_RESOURCE[resource] : template;
  switch (hook) {
    case "onIngress":
      return `export const tags = [];\n\nexport async function onIngress(ctx: IngressContext): Promise<IngressDecision> {\n  return { kind: "continue" };\n}\n`;
    case "onRoute":
      return `export const tags = [];\n\nexport async function onRoute(ctx: RouteContext): Promise<RouteDecision | undefined> {\n  const first = ctx.candidates[0];\n  if (!first) return undefined;\n  return {\n    kind: "selectRoute",\n    target: { providerId: first.provider.id, modelId: first.model.id, maxAttempts: 2 },\n    fallbacks: ctx.candidates.slice(1, 3).map((c) => ({ providerId: c.provider.id, modelId: c.model.id })),\n    reason: "custom_script_route",\n  };\n}\n`;
    case "onPrepareAttempt":
      return `export const tags = [];\n\nexport async function onPrepareAttempt(ctx: PrepareAttemptContext): Promise<PrepareAttemptDecision> {\n  return { kind: "continue" };\n}\n`;
    case "onResponse":
      return `export function onResponse(ctx: ResponseContext): ResponseDecision {\n  return { kind: "continue" };\n}\n`;
    case "onStreamEvent":
      return `export function onStreamEvent(ctx) {\n  return { action: "continue" };\n}\n`;
    case "onHealthCheck":
      return `export async function onHealthCheck(ctx: HealthCheckContext): Promise<HealthCheckDecision> {
  if (!ctx.availability.suspended && ctx.streak.error >= 3) {
    return { kind: "suspend", reason: ${JSON.stringify(i18n.t("catalogExtras.scriptsPane.healthSuspendReason"))} };
  }
  if (ctx.availability.suspended && ctx.streak.healthy >= 2) {
    return { kind: "resume", reason: ${JSON.stringify(i18n.t("catalogExtras.scriptsPane.healthResumeReason"))} };
  }
  return { kind: "continue" };
}`;
    case "onBilling":
      return `export async function onBilling(ctx) {\n  return {\n    status: "unpriced",\n  };\n}\n`;
    case "onInspector":
      return `export const configVersion = 1;

export function onInspector(ui: UiBuilder, config: UiConfig, ctx: InspectorContext) {
  ui.group("settings", "Script Configuration", { icon: "sliders", collapsible: true }, (g) => {
    g.row("Mode", (r) => {
      const mode = r.select("mode", {
        default: "standard",
        options: [
          { value: "standard", label: "Standard" },
          { value: "strict", label: "Strict" },
        ],
        publishToMeta: "scriptMode",
      });
      r.badge(mode === "strict" ? "Strict" : "Standard", mode === "strict" ? "warning" : "info");
    });

    g.row("Limits", { columns: 2 }, (r) => {
      r.number("timeoutMs", { label: "Timeout", default: 15000, min: 1000, max: 120000, unit: "ms" });
      r.slider("maxRetries", { label: "Max Retries", min: 0, max: 5, step: 1, default: 2 });
    });

    g.row("Action", (r) => {
      r.button("ping", "Test Action", { icon: "zap" }, async (c) => {
        c.ui.toast(\`Current mode: \${String(c.config.mode ?? "standard")}\`, "success");
      });
    });
  });
}

export function onValidate(config: Readonly<UiConfig>): ValidateResult {
  if (Number(config.timeoutMs ?? 0) < 1000) {
    return { valid: false, errors: [{ key: "timeoutMs", message: "Timeout must be at least 1000ms" }] };
  }
  return { valid: true };
}
`;
    case "blank":
      return `export const tags = [];\nexport const meta = {};\n`;
    default:
      return `export async function ${hook}(ctx) {\n  return { action: "continue" };\n}\n`;
  }
}

export function detectPrimaryScriptHook(code: string): string | null {
  const hooks = [
    "onHealthCheck",
    "onBilling",
    "onRoute",
    "onIngress",
    "onPrepareAttempt",
    "onStreamEvent",
    "onResponse",
    "onResponseHeaders",
    "onUpstreamError",
    "onFinalize",
    "onInspector",
  ];
  for (const hook of hooks) {
    const pattern = new RegExp(`export\\s+(?:async\\s+)?function\\s+${hook}\\b`);
    if (pattern.test(code)) return hook;
  }
  return null;
}

export function createClientKey(): string {
  if (typeof crypto !== "undefined" && typeof crypto.randomUUID === "function") {
    return crypto.randomUUID();
  }
  return `scr_${Date.now()}_${Math.random().toString(36).slice(2, 9)}`;
}

export function toScriptDrafts(scripts: readonly ScriptItem[]): ScriptDraftItem[] {
  return scripts.map((item) => ({
    ...item,
    clientKey: item.id || createClientKey(),
  }));
}

export type ScriptFileExt = ".ts" | ".js";

export function splitScriptSlug(rawSlug: string): {
  base: string;
  ext: ScriptFileExt;
  hasExplicitExt: boolean;
} {
  const trimmed = rawSlug.trim();
  if (/\.js$/i.test(trimmed)) {
    return { base: trimmed.slice(0, -3), ext: ".js", hasExplicitExt: true };
  }
  if (/\.ts$/i.test(trimmed)) {
    return { base: trimmed.slice(0, -3), ext: ".ts", hasExplicitExt: true };
  }
  return { base: trimmed, ext: ".ts", hasExplicitExt: false };
}

export function sanitizeScriptSlug(raw: string): string {
  const stripped = raw
    .trim()
    .replace(/\.(?:mts|cts|tsx|ts|mjs|cjs|jsx|js|json)$/i, "")
    .toLowerCase()
    .replace(/[^a-z0-9_-]+/g, "-")
    .replace(/^-+|-+$/g, "");
  return stripped || "script";
}

export function uniqueScriptSlug(baseSlug: string, existingSlugs: ReadonlySet<string>): string {
  const clean = sanitizeScriptSlug(baseSlug);
  if (!existingSlugs.has(clean)) return clean;
  let index = 2;
  while (existingSlugs.has(`${clean}-${index}`)) {
    index += 1;
  }
  return `${clean}-${index}`;
}

export function downloadScriptFile(script: Pick<ScriptItem, "slug" | "name" | "code">): void {
  const base = (script.slug || script.name || "script").trim();
  const safeBase = base.replace(/[\\/:*?"<>|]/g, "-");
  const fileName = /\.(?:ts|js|mts|mjs)$/i.test(safeBase) ? safeBase : `${safeBase}.ts`;
  const blob = new Blob([script.code], { type: "text/typescript;charset=utf-8" });
  const url = URL.createObjectURL(blob);
  const link = document.createElement("a");
  link.href = url;
  link.download = fileName;
  document.body.appendChild(link);
  link.click();
  link.remove();
  URL.revokeObjectURL(url);
}

export interface ParsedUploadedScript {
  slug: string;
  name: string;
  enabled: boolean;
  code: string;
}

export async function parseUploadedScriptFiles(
  files: readonly File[],
): Promise<{ imported: ParsedUploadedScript[]; errors: string[] }> {
  const imported: ParsedUploadedScript[] = [];
  const errors: string[] = [];

  for (const file of files) {
    if (file.size > MAX_SCRIPT_FILE_BYTES) {
      errors.push(i18n.t("catalogExtras.scriptsPane.errTooLarge", { name: file.name }));
      continue;
    }

    const lower = file.name.toLowerCase();
    const isJson = lower.endsWith(".json");
    const isCode = /\.(?:ts|js|mts|mjs)$/i.test(lower);
    if (!isJson && !isCode) {
      errors.push(i18n.t("catalogExtras.scriptsPane.errUnsupportedExt", { name: file.name }));
      continue;
    }

    const text = await file.text();
    if (isJson) {
      try {
        const parsed: unknown = JSON.parse(text);
        const parsedScripts =
          typeof parsed === "object" && parsed !== null && "scripts" in parsed
            ? (parsed as Record<string, unknown>).scripts
            : undefined;
        const list: unknown[] | null = Array.isArray(parsed)
          ? (parsed as unknown[])
          : Array.isArray(parsedScripts)
            ? (parsedScripts as unknown[])
            : null;
        if (!list) {
          errors.push(i18n.t("catalogExtras.scriptsPane.errJsonArray", { name: file.name }));
          continue;
        }
        for (let i = 0; i < list.length; i += 1) {
          const entry = list[i];
          if (typeof entry !== "object" || entry === null) continue;
          const obj = entry as Record<string, unknown>;
          const code = typeof obj.code === "string" ? obj.code : "";
          const rawSlug =
            typeof obj.slug === "string" && obj.slug.trim()
              ? obj.slug.trim()
              : `${sanitizeScriptSlug(file.name)}-${i + 1}`;
          const slug = sanitizeScriptSlug(rawSlug);
          const name =
            typeof obj.name === "string" && obj.name.trim() ? obj.name.trim() : slug;
          const enabled = typeof obj.enabled === "boolean" ? obj.enabled : true;
          imported.push({ slug, name, enabled, code });
        }
      } catch {
        errors.push(i18n.t("catalogExtras.scriptsPane.errJsonParse", { name: file.name }));
      }
      continue;
    }

    const slug = sanitizeScriptSlug(file.name);
    const name = file.name.replace(/\.(?:ts|js|mts|mjs)$/i, "") || slug;
    imported.push({
      slug,
      name,
      enabled: true,
      code: text,
    });
  }

  return { imported, errors };
}
