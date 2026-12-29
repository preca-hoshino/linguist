import type { CatalogResource } from "./types";

/** Backend script scopes (mirrors `src/script_engine/compiler.rs`). */
export type ScriptHookScope =
  | "project"
  | "callModel"
  | "route"
  | "model"
  | "provider"
  | "mcpEndpoint"
  | "mcpRoute"
  | "mcpServer"
  | "mcpTool";

export type ScriptHookGroup = "lifecycle" | "mcp" | "config";

export interface ScriptHookSpec {
  readonly name: string;
  readonly group: ScriptHookGroup;
  readonly scopes: readonly ScriptHookScope[];
}

/** All scopes permitted for config/inspector lifecycle hooks. */
export const ALL_SCRIPT_SCOPES: readonly ScriptHookScope[] = [
  "project",
  "callModel",
  "route",
  "model",
  "provider",
  "mcpEndpoint",
  "mcpRoute",
  "mcpServer",
  "mcpTool",
];

export const CONFIG_HOOK_NAMES = [
  "onConfigMigrate",
  "onValidate",
  "onInspectorInit",
  "onInspector",
  "onInspectorReset",
  "onScriptEnable",
  "onScriptDisable",
] as const;

export type ConfigHookName = (typeof CONFIG_HOOK_NAMES)[number];

/** Canonical lifecycle hook registry (mirrors compiler.rs `HOOK_SPECS`). */
export const SCRIPT_HOOK_SPECS = [
  { name: "onIngress", group: "lifecycle", scopes: ["project", "callModel"] },
  { name: "onRoute", group: "lifecycle", scopes: ["route"] },
  { name: "onPrepareAttempt", group: "lifecycle", scopes: ["model", "provider"] },
  { name: "onResponseHeaders", group: "lifecycle", scopes: ["provider", "model", "route", "callModel", "project"] },
  { name: "onResponse", group: "lifecycle", scopes: ["provider", "model", "route", "callModel", "project"] },
  { name: "onStreamEvent", group: "lifecycle", scopes: ["provider", "model", "route", "callModel", "project"] },
  { name: "onUpstreamError", group: "lifecycle", scopes: ["provider", "model", "route", "callModel", "project"] },
  { name: "onBilling", group: "lifecycle", scopes: ["provider", "model"] },
  { name: "onFinalize", group: "lifecycle", scopes: ["route", "callModel", "project"] },
  { name: "onHealthCheck", group: "lifecycle", scopes: ["provider"] },
  { name: "onMcpIngress", group: "mcp", scopes: ["mcpEndpoint"] },
  { name: "onMcpListTools", group: "mcp", scopes: ["mcpRoute"] },
  { name: "onMcpRoute", group: "mcp", scopes: ["mcpRoute"] },
  { name: "onMcpPrepareAttempt", group: "mcp", scopes: ["mcpTool", "mcpServer"] },
  { name: "onMcpResponse", group: "mcp", scopes: ["mcpServer", "mcpTool", "mcpRoute", "mcpEndpoint"] },
  { name: "onMcpStreamEvent", group: "mcp", scopes: ["mcpServer", "mcpTool", "mcpRoute", "mcpEndpoint"] },
  { name: "onMcpUpstreamError", group: "mcp", scopes: ["mcpServer", "mcpTool", "mcpRoute", "mcpEndpoint"] },
  { name: "onMcpBilling", group: "mcp", scopes: ["mcpTool", "mcpServer"] },
  { name: "onMcpFinalize", group: "mcp", scopes: ["mcpRoute", "mcpEndpoint"] },
  { name: "onMcpHealthCheck", group: "mcp", scopes: ["mcpServer"] },
  { name: "onConfigMigrate", group: "config", scopes: ALL_SCRIPT_SCOPES },
  { name: "onValidate", group: "config", scopes: ALL_SCRIPT_SCOPES },
  { name: "onInspectorInit", group: "config", scopes: ALL_SCRIPT_SCOPES },
  { name: "onInspector", group: "config", scopes: ALL_SCRIPT_SCOPES },
  { name: "onInspectorReset", group: "config", scopes: ALL_SCRIPT_SCOPES },
  { name: "onScriptEnable", group: "config", scopes: ALL_SCRIPT_SCOPES },
  { name: "onScriptDisable", group: "config", scopes: ALL_SCRIPT_SCOPES },
] as const satisfies readonly ScriptHookSpec[];

export const ALL_HOOK_NAMES = SCRIPT_HOOK_SPECS.map((spec) => spec.name);

export const HOOK_SPEC_BY_NAME: Readonly<Record<string, ScriptHookSpec>> = Object.fromEntries(
  SCRIPT_HOOK_SPECS.map((spec) => [spec.name, spec]),
);

export type ScriptHookName = (typeof SCRIPT_HOOK_SPECS)[number]["name"];

export function hooksForScope(scope: ScriptHookScope): ScriptHookName[] {
  return SCRIPT_HOOK_SPECS.filter((spec) => (spec.scopes as readonly ScriptHookScope[]).includes(scope)).map(
    (spec) => spec.name,
  );
}

const CATALOG_RESOURCE_SCOPE: Record<CatalogResource, ScriptHookScope> = {
  providers: "provider",
  "provider-models": "model",
  projects: "project",
  "project-models": "callModel",
  routes: "route",
};

export function hooksForCatalogResource(resource: CatalogResource): ScriptHookName[] {
  return hooksForScope(CATALOG_RESOURCE_SCOPE[resource]);
}

export type McpScriptKind = "mcpServer" | "mcpEndpoint" | "mcpRoute";

const MCP_KIND_SCOPE: Record<McpScriptKind, ScriptHookScope> = {
  mcpServer: "mcpServer",
  mcpEndpoint: "mcpEndpoint",
  mcpRoute: "mcpRoute",
};

export function hooksForMcpKind(kind: McpScriptKind): ScriptHookName[] {
  return hooksForScope(MCP_KIND_SCOPE[kind]);
}
