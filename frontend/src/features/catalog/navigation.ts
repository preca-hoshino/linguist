import { i18n } from "@/i18n";
import type { CatalogResource } from "./types";

export const CATALOG_RESOURCES: readonly CatalogResource[] = [
  "providers",
  "provider-models",
  "projects",
  "project-models",
  "routes",
];

export function getCatalogTitle(resource: CatalogResource): string {
  return i18n.t(`catalog.titles.${resource}`);
}

export function catalogPath(resource: CatalogResource, filters: Record<string, string> = {}) {
  const search = new URLSearchParams(filters).toString();
  return `/${resource}${search ? `?${search}` : ""}`;
}
