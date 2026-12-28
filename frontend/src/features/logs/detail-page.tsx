import { useCallback, useEffect } from "react";
import { Router } from "lucide-react";
import { useTranslation } from "react-i18next";
import { useParams } from "react-router";
import {
  DetailBackLink,
  DetailPageLayout,
  DetailPageView,
  LogTopology,
  useDetailBackTo,
  useDetailData,
} from "@/components/detail-page";
import { LogEntity } from "@/components/detail-page/log-entity";
import { useAuth } from "@/context/auth-provider";
import { usePageTitle } from "@/hooks/use-page-title";
import { fetchRecentRequests } from "@/features/dashboard/api";
import type { RecentRequestItem } from "@/features/dashboard/types";
import { MODEL_TYPE_META, normalizeModelType } from "@/features/catalog/model-types";
import { catalogDetailPath } from "@/features/catalog/navigation";
import { getLoggedRequestPhase } from "./lifecycle";

class RequestLogNotFoundError extends Error {
  readonly status = 404;
  constructor() {
    super("not_found");
    this.name = "RequestLogNotFoundError";
  }
}

class RequestLogsRequestError extends Error {
  constructor(
    readonly status: number,
    message: string,
  ) {
    super(message);
    this.name = "RequestLogsRequestError";
  }
}

async function fetchRequestLogRows(signal: AbortSignal): Promise<RecentRequestItem[]> {
  try {
    const res = await fetchRecentRequests({ page: 1, pageSize: 100 }, signal);
    return res.items;
  } catch (err) {
    if (err instanceof Error && "status" in err) {
      const status = (err as { status?: unknown }).status;
      if (typeof status === "number") throw new RequestLogsRequestError(status, err.message);
    }
    throw err;
  }
}

function ModelLogTopology({ item, backTo }: { readonly item: RecentRequestItem; readonly backTo: string }) {
  const { t } = useTranslation();
  usePageTitle(`${t("logs.title")} · ${item.requestUid.slice(0, 8)}`);

  const failed = getLoggedRequestPhase(item) === "failed";
  const projectName =
    item.projectId === "system"
      ? t("logs.system")
      : item.projectName || item.projectSlug || item.projectId;
  const modelType = normalizeModelType(item.modelType);
  const endpointSuffix = MODEL_TYPE_META[modelType].endpointSuffix;

  return (
    <div className="space-y-4">
      <DetailBackLink backTo={backTo} />
      <LogTopology
        source={{
          icon: undefined,
          title: <LogEntity id={item.projectId || "system"} slug={item.projectSlug || ""} name={projectName} icon={item.projectIcon || "system"} to={item.projectId && item.projectId !== "system" ? catalogDetailPath("projects", item.projectId) : undefined} parent />,
          badge: item.callModelId ? <LogEntity id={item.callModelId} slug={item.callModelSlug || ""} name={item.callModelName || item.callModelSlug || item.callModelId} icon={item.callModelIcon || ""} to={catalogDetailPath("project-models", item.callModelId)} /> : undefined,
        }}
        sourceEdge={<span className="mono">{endpointSuffix}</span>}
        gateway={{
          icon: <Router className="size-5" />,
          title: t("brand.name"),
          badge: item.routeRuleId ? (
            <LogEntity
              id={item.routeRuleId}
              slug={item.routeRuleName || item.routeRuleId}
              name={item.routeRuleName || item.routeRuleId}
              icon={item.routeRuleIcon || "route"}
              to={catalogDetailPath("routes", item.routeRuleId)}
              parent
            />
          ) : item.routeRuleName ? (
            <span className="text-xs font-medium text-muted-foreground">{item.routeRuleName}</span>
          ) : undefined,
        }}
        targetEdge={
          item.providerSlug ? <span className="mono">{item.providerSlug}</span> : undefined
        }
        targetEdgeError={failed}
        target={{
          title: <LogEntity id={item.providerId || ""} slug={item.providerSlug || ""} name={item.providerName || item.providerSlug || item.providerId} icon={item.providerIcon || ""} to={item.providerId ? catalogDetailPath("providers", item.providerId) : undefined} parent />,
          badge: item.modelId ? <LogEntity id={item.modelId} slug={item.modelSlug || ""} name={item.modelName || item.modelSlug || item.modelId} icon={item.modelIcon || ""} to={catalogDetailPath("provider-models", item.modelId)} /> : undefined,
        }}
      />
    </div>
  );
}

export function ModelLogDetailPage() {
  const { requestUid = "" } = useParams();
  const { handleUnauthorized } = useAuth();
  const backTo = useDetailBackTo("/model-logs");

  const request = useCallback(
    async (signal: AbortSignal) => {
      const rows = await fetchRequestLogRows(signal);
      const row = rows.find((item) => item.requestUid === requestUid);
      if (!row) throw new RequestLogNotFoundError();
      return row;
    },
    [requestUid],
  );
  const state = useDetailData(request);

  useEffect(() => {
    if (
      (state.error instanceof RequestLogsRequestError && state.error.status === 401) ||
      (state.error instanceof Error &&
        "status" in state.error &&
        (state.error as { status?: unknown }).status === 401)
    ) {
      handleUnauthorized();
    }
  }, [state.error, handleUnauthorized]);

  return (
    <DetailPageLayout>
      <DetailPageView
        backTo={backTo}
        state={state}
        errorMessage={state.error instanceof Error ? state.error.message : null}
        renderBanner={(item) => <ModelLogTopology item={item} backTo={backTo} />}
      />
    </DetailPageLayout>
  );
}
