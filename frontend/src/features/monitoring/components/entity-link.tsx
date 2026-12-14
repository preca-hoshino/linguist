import { useMemo } from "react";
import { useTranslation } from "react-i18next";
import { Link } from "react-router";
import { catalogPath } from "@/features/catalog/navigation";
import type { FilterEntityItem } from "@/features/dashboard/types";
import { RankedModelInfo } from "@/features/dashboard/components/ranked-model-info";
import { LobeIcon } from "@/components/lobe-icon";
import type { MonitoringMeta } from "../types";

export interface ResolvedEntity {
  id: string;
  slug: string;
  name: string;
  icon: string;
  parentId?: string;
  parentIcon?: string;
  to?: string;
}

export function useMonitoringDirectory(meta?: MonitoringMeta) {
  const { t } = useTranslation();
  return useMemo(() => {
    const providerMap = new Map<string, FilterEntityItem>();
    for (const p of meta?.providers ?? []) providerMap.set(p.id, p);

    const projectMap = new Map<string, FilterEntityItem>();
    for (const p of meta?.projects ?? []) projectMap.set(p.id, p);

    const modelMap = new Map<string, FilterEntityItem>();
    for (const m of meta?.models ?? []) modelMap.set(m.id, m);

    const callModelMap = new Map<string, FilterEntityItem>();
    const callModelBySlug = new Map<string, FilterEntityItem>();
    for (const cm of meta?.callModels ?? []) {
      callModelMap.set(cm.id, cm);
      if (cm.slug) callModelBySlug.set(cm.slug, cm);
    }

    const routeById = new Map<string, FilterEntityItem>();
    const routeByName = new Map<string, FilterEntityItem>();
    for (const r of meta?.routes ?? []) {
      routeById.set(r.id, r);
      routeByName.set(r.name, r);
    }

    const modelProviders = meta?.modelProviders ?? {};
    const callModelProjects = meta?.callModelProjects ?? {};

    const resolveProvider = (id: string, fallbackName?: string): ResolvedEntity => {
      const item = providerMap.get(id);
      const name = item?.name || fallbackName || id;
      const slug = item?.slug || "";
      const icon = item?.icon || "";
      return {
        id,
        slug,
        name,
        icon,
        to: item ? catalogPath("providers", { edit: id }) : undefined,
      };
    };

    const resolveProject = (id: string, fallbackName?: string): ResolvedEntity => {
      if (id === "system") {
        return {
          id,
          slug: "",
          name: t("logs.system"),
          icon: "system",
        };
      }
      const item = projectMap.get(id);
      const name = item?.name || fallbackName || id;
      const slug = item?.slug || "";
      const icon = item?.icon || "";
      return {
        id,
        slug,
        name,
        icon,
        to: item ? catalogPath("projects", { edit: id }) : undefined,
      };
    };

    const resolveModel = (
      idOrComposite: string,
      fallbackName?: string,
      explicitProviderId?: string,
    ): ResolvedEntity => {
      const slashIdx = idOrComposite.indexOf("/");
      const compositeProviderId = slashIdx > 0 ? idOrComposite.slice(0, slashIdx) : undefined;
      const modelId = slashIdx > 0 ? idOrComposite.slice(slashIdx + 1) : idOrComposite;
      const item = modelMap.get(modelId);
      const providerId = explicitProviderId ?? compositeProviderId ?? modelProviders[modelId];
      const provider = providerId ? providerMap.get(providerId) : undefined;
      const name = item?.name || fallbackName || modelId;
      const slug = item?.slug || "";
      const icon = item?.icon || provider?.icon || "";
      return {
        id: modelId,
        slug,
        name,
        icon,
        parentId: providerId,
        parentIcon: provider?.icon ?? "",
        to:
          item && providerId
            ? catalogPath("provider-models", { provider_id: providerId, edit: modelId })
            : undefined,
      };
    };

    const resolveCallModel = (idOrSlug: string, fallbackName?: string): ResolvedEntity => {
      if (idOrSlug === "health_probe") {
        return {
          id: idOrSlug,
          slug: "",
          name: fallbackName || idOrSlug,
          icon: "system",
          parentIcon: "system",
        };
      }
      const item = callModelMap.get(idOrSlug) ?? callModelBySlug.get(idOrSlug);
      const id = item?.id ?? idOrSlug;
      const projectId = callModelProjects[id];
      const project = projectId ? projectMap.get(projectId) : undefined;
      const name = item?.name || fallbackName || idOrSlug;
      const slug = item?.slug || (item ? "" : idOrSlug);
      const icon = item?.icon || project?.icon || "";
      return {
        id,
        slug,
        name,
        icon,
        parentId: projectId,
        parentIcon: project?.icon ?? "",
        to:
          item && projectId
            ? catalogPath("project-models", { project_id: projectId, edit: id })
            : undefined,
      };
    };

    const resolveRoute = (nameOrId: string): ResolvedEntity => {
      const item = routeById.get(nameOrId) ?? routeByName.get(nameOrId);
      const id = item?.id ?? nameOrId;
      const name = item?.name || nameOrId;
      const slug = item?.slug || "";
      const icon = item?.icon || "";
      return {
        id,
        slug,
        name,
        icon,
        to: item ? catalogPath("routes", { edit: item.id }) : undefined,
      };
    };

    return {
      resolveProvider,
      resolveProject,
      resolveModel,
      resolveCallModel,
      resolveRoute,
    };
  }, [meta, t]);
}

export function MonitoringModelCell({ entity }: { entity: ResolvedEntity }) {
  return (
    <RankedModelInfo
      modelIcon={entity.icon}
      modelName={entity.name}
      modelSlug={entity.slug || undefined}
      modelId={entity.id}
      providerIcon={entity.parentIcon ?? ""}
      to={entity.to}
    />
  );
}

export function MonitoringEntityCell({
  entity,
  size = 20,
}: {
  entity: ResolvedEntity;
  size?: number;
}) {
  const inner = (
    <div className="flex min-w-0 items-center gap-3">
      <div className="flex size-9 shrink-0 items-center justify-center rounded-lg border bg-background shadow-xs">
        <LobeIcon slug={entity.icon} label={entity.name} size={size} />
      </div>
      <div className="flex min-w-0 flex-col justify-center gap-0.5">
        <div className="truncate text-sm font-semibold text-foreground" title={entity.name}>
          {entity.name}
        </div>
        {entity.slug && entity.slug !== entity.name ? (
          <div className="mono truncate text-[11px] text-muted-foreground" title={entity.slug}>
            {entity.slug}
          </div>
        ) : null}
      </div>
    </div>
  );

  if (entity.to) {
    return (
      <Link
        to={entity.to}
        className="-mx-2 -my-1 inline-flex w-fit max-w-[calc(100%+1rem)] min-w-0 items-center rounded-lg px-2 py-1 transition-colors hover:bg-muted/70 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
      >
        {inner}
      </Link>
    );
  }

  return <div className="flex min-w-0 items-center">{inner}</div>;
}
