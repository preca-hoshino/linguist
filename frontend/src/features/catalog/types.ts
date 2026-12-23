export type CatalogResource =
  | "providers"
  | "provider-models"
  | "projects"
  | "project-models"
  | "routes";

export type ModelType = "chat" | "rerank" | "embedding" | "decision" | "image";

export interface DeclarativeRouteMatch {
  projects?: string[];
  callModels?: string[];
  requireModelTags?: string[];
  onlyWhenStream?: boolean | null;
}

export type DeclarativeRouteStrategy =
  | { kind: "priority" }
  | { kind: "lowestLatency"; metric?: "avg" | "p95" }
  | { kind: "fastestTps" }
  | { kind: "lowestErrorRate" }
  | { kind: "weighted" };

export interface DeclarativeRouteTarget {
  providerId: string;
  modelId: string;
  maxAttempts?: number;
  timeoutMs?: number | null;
  retryStatusCodes?: number[] | null;
  weight?: number;
}

export interface DeclarativeRouteConfig {
  match?: DeclarativeRouteMatch;
  strategy?: DeclarativeRouteStrategy;
  targets?: DeclarativeRouteTarget[];
  maxFallbacks?: number | null;
  rewriteResponseModel?: boolean;
}

export interface RouteSimulationTraceEntry {
  ruleId: string;
  slug: string;
  name: string;
  modelType: ModelType | null;
  mode: "declarative" | "script" | "hybrid";
  outcome:
    | "skipped_by_type"
    | "skipped_by_match"
    | "skipped_by_no_candidates"
    | "all_suspended"
    | "script_skip"
    | "script_continue"
    | "selected"
    | "rejected";
  detail: string;
  target?: { providerId: string; modelId: string; maxAttempts?: number };
  fallbacks?: Array<{ providerId: string; modelId: string; maxAttempts?: number }>;
}

export interface RouteSimulationAttemptPreview {
  role: "primary" | "fallback";
  providerId: string;
  providerName: string;
  modelId: string;
  modelName: string;
  modelType?: ModelType;
  maxAttempts?: number;
  timeoutMs?: number | null;
  retryStatusCodes?: number[] | null;
  url?: string;
  headers?: Record<string, string>;
  body?: JsonObject;
  rejected?: { statusCode: number; message: string };
  error?: string;
}

export interface RouteSimulationResult {
  ok: boolean;
  stage: string;
  modelType?: ModelType;
  endpointPath?: string;
  statusCode?: number;
  error?: string;
  validationWarning?: string | null;
  selectedRule?: {
    id: string;
    name?: string | null;
    reason?: string | null;
    rewriteResponseModel: boolean;
    target: { providerId: string; modelId: string; maxAttempts: number };
    fallbacks: Array<{ providerId: string; modelId: string; maxAttempts: number }>;
  };
  localResponse?: {
    statusCode: number;
    headers: Record<string, string>;
    body: JsonValue;
  };
  candidateStats?: {
    totalEnabled: number;
    matchingType: number;
    excludedByType: number;
    excludedSuspended: number;
  };
  candidates: Array<{
    providerId: string;
    providerSlug: string;
    providerName: string;
    modelId: string;
    modelSlug: string;
    modelName: string;
    modelType?: ModelType;
    tags: string[];
    metrics: Record<string, unknown>;
  }>;
  trace: RouteSimulationTraceEntry[];
  attemptPreviews: RouteSimulationAttemptPreview[];
}

export type JsonValue = null | boolean | number | string | JsonValue[] | JsonObject;
export interface JsonObject {
  [key: string]: JsonValue;
}

export interface InspectorFieldMessage {
  key?: string | null;
  groupId?: string | null;
  message: string;
}

export interface NamedItem {
  enabled?: boolean;
  id: string;
  slug: string;
  name: string;
  icon?: string;
  modelType?: ModelType | null;
}

export interface ScriptSummaryItem {
  id: string;
  slug: string;
  name: string;
  enabled: boolean;
  hasInspector?: boolean;
}

export interface ScriptItem {
  id: string;
  slug: string;
  name: string;
  enabled: boolean;
  code: string;
  config?: JsonObject;
  configVersion?: number;
  secretValues?: Record<string, string | null>;
  secretKeys?: string[];
  hasInspector?: boolean;
}

interface CatalogBaseItem extends NamedItem {
  icon: string;
  enabled: boolean;
  position: number | null;
  scriptCount: number;
  scriptsSummary: ScriptSummaryItem[];
  derivedTags: string[];
  derivedMeta: JsonObject;
  derivedHooks: string[];
}

export interface ParentItem extends CatalogBaseItem {
  modelCount: number;
  modelTypes?: Partial<Record<ModelType, number>>;
  allowedModelTypes?: ModelType[];
}

export interface ProviderModel extends CatalogBaseItem {
  providerId: string;
  providerSlug: string;
  providerName: string;
  providerIcon: string;
  modelType: ModelType;
}

export interface ProjectModel extends CatalogBaseItem {
  projectId: string;
  projectSlug: string;
  projectName: string;
  projectIcon: string;
  modelType: ModelType;
}

export interface CatalogRoute extends CatalogBaseItem {
  modelType?: ModelType | null;
  routeConfig?: DeclarativeRouteConfig | null;
}

export interface ListItems {
  providers: ParentItem;
  "provider-models": ProviderModel;
  projects: ParentItem;
  "project-models": ProjectModel;
  routes: CatalogRoute;
}

export interface DetailItems {
  providers: ParentItem & {
    hasApiKey: boolean;
    healthCheckEnabled: boolean;
    healthCheckModelId: string | null;
    apiKey?: string;
    models: NamedItem[];
    scripts: ScriptItem[];
  };
  "provider-models": ProviderModel & {
    scripts: ScriptItem[];
  };
  projects: ParentItem & {
    apiKey: string;
    previousApiKeyExpiresAt?: string | null;
    callModels: NamedItem[];
    scripts: ScriptItem[];
  };
  "project-models": ProjectModel & {
    scripts: ScriptItem[];
  };
  routes: CatalogRoute & {
    scripts: ScriptItem[];
  };
}

export interface CatalogDetails<T extends CatalogResource> {
  revision: number;
  item: DetailItems[T];
}

export interface CatalogPageData<T extends CatalogResource> {
  items: ListItems[T][];
  page: number;
  pageSize: number;
  total: number;
  hasNext: boolean;
  revision: number;
  typeCounts?: Record<string, number>;
}

export type CatalogBatchAction = "enable" | "disable" | "delete";

export interface CatalogStatus {
  revision: number;
  loadedRevision: number;
  updatedAt: string | null;
  writeMode: "postgres";
  syncError: string | null;
}

export type ScriptScope =
  | "project"
  | "callModel"
  | "route"
  | "model"
  | "provider"
  | "mcpServer"
  | "mcpEndpoint"
  | "mcpRoute"
  | "mcpTool";

export interface McpCompiledBinding {
  endpoints: string[];
  server: string;
  fallbacks: string[];
  enabled: boolean;
  namespacePrefix: string;
  allowTools?: string[] | null;
  denyTools: string[];
  readOnlyOnly: boolean;
}

export interface ValidateScriptsResult {
  ok: boolean;
  contractVersion?: number;
  tags?: string[];
  meta?: JsonObject;
  hooks?: string[];
  bindings?: McpCompiledBinding[];
  hasInspector?: boolean;
  configVersion?: number;
  normalizedConfig?: JsonObject;
  secretKeys?: string[];
  warnings?: InspectorFieldMessage[];
  error?: string;
  message?: string;
}

export type IconVariant = "color" | "mono" | "text";

export interface IconCatalogItem {
  slug: string;
  name: string;
  baseName: string;
  variant: IconVariant;
}

export interface IconPack {
  id: string;
  label: string;
  icons: IconCatalogItem[];
}

export interface IconCatalogResponse {
  packs: IconPack[];
}

export type CatalogDialogTab = "properties" | "scripts";

export interface ScriptDraftItem extends ScriptItem {
  clientKey: string;
}

export { CATALOG_RESOURCES, catalogPath, getCatalogTitle } from "./navigation";
export { useCatalogQuery, useCatalogRequest } from "./use-catalog-request";
