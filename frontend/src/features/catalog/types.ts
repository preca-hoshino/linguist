export type CatalogResource =
  | "providers"
  | "provider-models"
  | "projects"
  | "project-models"
  | "routes";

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
}

export interface ProviderModel extends CatalogBaseItem {
  providerId: string;
  providerSlug: string;
  providerName: string;
  providerIcon: string;
}

export interface ProjectModel extends CatalogBaseItem {
  projectId: string;
  projectSlug: string;
  projectName: string;
  projectIcon: string;
}

export type CatalogRoute = CatalogBaseItem;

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
