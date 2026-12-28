import { i18n } from "@/i18n";
import type { CatalogResource } from "./types";

export const CATALOG_RESOURCES: readonly CatalogResource[] = [
  "providers",
  "provider-models",
  "projects",
  "project-models",
  "routes",
];

/** Frontend page paths for the model-gateway catalog (API paths keep the bare resource name). */
export function catalogListPath(resource: CatalogResource): string {
  return `/model-${resource}`;
}

export function getCatalogTitle(resource: CatalogResource): string {
  return i18n.t(`catalog.titles.${resource}`);
}

export function catalogPath(resource: CatalogResource, filters: Record<string, string> = {}) {
  const search = new URLSearchParams(filters).toString();
  return `${catalogListPath(resource)}${search ? `?${search}` : ""}`;
}

export function catalogDetailPath(
  resource: CatalogResource,
  id: string,
  filters: Record<string, string> = {},
) {
  const search = new URLSearchParams(filters).toString();
  return `${catalogListPath(resource)}/${encodeURIComponent(id)}${search ? `?${search}` : ""}`;
}
