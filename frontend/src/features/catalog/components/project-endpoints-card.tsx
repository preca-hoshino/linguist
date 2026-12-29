import { useMemo, useState } from "react";
import { Link } from "react-router";
import { useTranslation } from "react-i18next";
import {
  Check,
  ChevronDown,
  ChevronRight,
  Copy,
  Globe,
  Plus,
  Shield,
  Terminal,
} from "lucide-react";
import { toast } from "sonner";
import { cn } from "@/lib/utils";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Label } from "@/components/ui/label";
import {
  buildCurlExample,
  buildProjectBaseUrl,
  buildProjectEndpointPath,
  buildProjectEndpointUrl,
  MODEL_TYPE_LIST,
  MODEL_TYPE_META,
  normalizeModelType,
} from "../model-types";
import { catalogDetailPath, catalogPath, type ModelType, type NamedItem } from "../types";
import { ModelTypeBadge } from "./model-type-tabs";

interface ProjectEndpointsCardProps {
  mode: "create" | "edit";
  projectId: string;
  projectSlug: string;
  apiKey: string;
  callModels: NamedItem[];
  allowedModelTypes: ModelType[];
  onChangeAllowedTypes?: (next: ModelType[]) => void;
  /** Hides edit-only affordances when rendered on a read-only detail page. */
  readOnly?: boolean;
}

export function ProjectEndpointsCard({
  mode,
  projectId,
  projectSlug,
  apiKey,
  callModels,
  allowedModelTypes,
  onChangeAllowedTypes = () => {},
  readOnly = false,
}: ProjectEndpointsCardProps) {
  const { t } = useTranslation();
  const [copiedId, setCopiedId] = useState<string | null>(null);
  const [showUnconfigured, setShowUnconfigured] = useState(false);

  const baseUrl = buildProjectBaseUrl(projectSlug);
  const modelsDiscoveryUrl = `${baseUrl}/models`;

  const modelsByType = useMemo(() => {
    const grouped: Record<ModelType, NamedItem[]> = {
      chat: [],
      rerank: [],
      embedding: [],
      decision: [],
      image: [],
    };
    for (const cm of callModels) {
      const mt = normalizeModelType(cm.modelType);
      grouped[mt].push(cm);
    }
    return grouped;
  }, [callModels]);

  const activeTypes = useMemo(
    () => MODEL_TYPE_LIST.filter((mt) => modelsByType[mt].length > 0),
    [modelsByType],
  );
  const unconfiguredTypes = useMemo(
    () => MODEL_TYPE_LIST.filter((mt) => modelsByType[mt].length === 0),
    [modelsByType],
  );

  const visibleActiveTypes =
    mode === "create" || activeTypes.length === 0 ? MODEL_TYPE_LIST : activeTypes;

  function copyValue(id: string, text: string, label: string) {
    void navigator.clipboard.writeText(text);
    setCopiedId(id);
    toast.success(label);
    window.setTimeout(() => {
      setCopiedId((cur) => (cur === id ? null : cur));
    }, 1500);
  }

  function toggleAllowedType(mt: ModelType) {
    if (readOnly) return;
    const next = allowedModelTypes.includes(mt)
      ? allowedModelTypes.filter((x) => x !== mt)
      : [...allowedModelTypes, mt];
    onChangeAllowedTypes(next);
  }

  return (
    <div className="space-y-3.5">
      {/* Unified OpenAI SDK Base URL */}
      <div className="space-y-1.5">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <Label className="flex items-center gap-1.5 text-xs font-medium text-muted-foreground">
            <Globe className="size-3.5" />
            <span>{t("catalogExtras.endpoints.baseUrlLabel")}</span>
          </Label>
          <button
            type="button"
            onClick={() => {
              copyValue(
                "models-discovery",
                modelsDiscoveryUrl,
                t("catalogExtras.endpoints.copiedDiscovery"),
              );
            }}
            className="mono inline-flex items-center gap-1 rounded-md border border-border bg-background/70 px-2 py-0.5 text-[10px] text-muted-foreground transition-colors hover:border-primary/40 hover:text-foreground"
          >
            {copiedId === "models-discovery" ? (
              <Check className="size-2.5 text-emerald-600 dark:text-emerald-400" />
            ) : (
              <Copy className="size-2.5" />
            )}
            <span>GET /v1/models</span>
          </button>
        </div>
        <div className="flex items-center gap-2">
          <div className="flex h-9 min-w-0 flex-1 items-center rounded-lg border border-input bg-background/75 px-3">
            <code className="mono truncate text-xs text-foreground">{baseUrl}</code>
          </div>
          <Button
            type="button"
            variant="outline"
            size="sm"
            className="h-9 shrink-0 gap-1.5 rounded-lg px-3"
            onClick={() => {
              copyValue("base-url", baseUrl, t("catalogExtras.endpoints.copiedBaseUrl"));
            }}
          >
            {copiedId === "base-url" ? <Check className="size-3.5" /> : <Copy className="size-3.5" />}
            <span>{copiedId === "base-url" ? t("common.copied") : t("common.copy")}</span>
          </Button>
        </div>
      </div>

      {/* Multi-Model Endpoint Directory */}
      <div className="space-y-2">
        <div className="flex items-center justify-between gap-2">
          <span className="text-xs font-medium text-muted-foreground">
            {mode === "edit" && !readOnly && activeTypes.length > 0
              ? t("catalogExtras.endpoints.activeEndpointsTitle", { count: activeTypes.length })
              : t("catalogExtras.endpoints.allEndpointsPreviewTitle")}
          </span>
          <span className="text-[11px] text-muted-foreground">
            {t("catalogExtras.endpoints.onePathRule")}
          </span>
        </div>

        <div className="space-y-2">
          {visibleActiveTypes.map((mt) => {
            const models = modelsByType[mt];
            const path = buildProjectEndpointPath(projectSlug, mt);
            const fullUrl = buildProjectEndpointUrl(projectSlug, mt);
            const firstModelSlug = models[0]?.slug || `my-${mt}-model`;
            const blockedByWhitelist =
              allowedModelTypes.length > 0 && !allowedModelTypes.includes(mt);

            return (
              <div
                key={mt}
                className={cn(
                  "rounded-xl border bg-background/75 p-2.5 transition-colors",
                  blockedByWhitelist
                    ? "border-border opacity-60"
                    : "border-border hover:border-primary/30",
                )}
              >
                <div className="flex flex-wrap items-center justify-between gap-2">
                  <div className="flex min-w-0 items-center gap-2">
                    <ModelTypeBadge type={mt} />
                    <span className="truncate text-[11px] text-muted-foreground">
                      {t(`catalogExtras.modelTypes.full.${mt}` as never)}
                    </span>
                    {blockedByWhitelist ? (
                      <Badge variant="outline" className="px-1.5 py-0 text-[10px] text-amber-700 dark:text-amber-400">
                        {t("catalogExtras.endpoints.restricted")}
                      </Badge>
                    ) : null}
                  </div>
                  <div className="flex shrink-0 items-center gap-1.5">
                    {models.length > 0 ? (
                      <Badge variant="secondary" className="mono px-1.5 py-0 text-[10px]">
                        {t("catalog.modelCount", { count: models.length })}
                      </Badge>
                    ) : null}
                    <Button
                      type="button"
                      variant="ghost"
                      size="sm"
                      className="h-6.5 gap-1 px-2 text-[11px]"
                      onClick={() => {
                        copyValue(
                          `url:${mt}`,
                          fullUrl,
                          t("catalogExtras.endpoints.copiedEndpointUrl", { path }),
                        );
                      }}
                    >
                      {copiedId === `url:${mt}` ? (
                        <Check className="size-3 text-emerald-600 dark:text-emerald-400" />
                      ) : (
                        <Copy className="size-3" />
                      )}
                      <span>URL</span>
                    </Button>
                    <Button
                      type="button"
                      variant="ghost"
                      size="sm"
                      className="h-6.5 gap-1 px-2 text-[11px]"
                      onClick={() => {
                        const snippet = buildCurlExample(projectSlug, mt, firstModelSlug, apiKey);
                        copyValue(
                          `curl:${mt}`,
                          snippet,
                          t("catalogExtras.endpoints.copiedCurl", {
                            type: t(`catalogExtras.modelTypes.labels.${mt}` as never),
                          }),
                        );
                      }}
                    >
                      {copiedId === `curl:${mt}` ? (
                        <Check className="size-3 text-emerald-600 dark:text-emerald-400" />
                      ) : (
                        <Terminal className="size-3" />
                      )}
                      <span>cURL</span>
                    </Button>
                  </div>
                </div>

                <div className="mt-1.5 flex items-center gap-1.5 rounded-md border border-border bg-muted/35 px-2 py-1">
                  <span className="mono text-[10px] font-semibold text-primary">POST</span>
                  <code className="mono truncate text-[11px] text-foreground">{path}</code>
                </div>

                {models.length > 0 ? (
                  <div className="mt-2 flex flex-wrap items-center gap-1">
                    {models.slice(0, 6).map((cm) => (
                      <Link
                        key={cm.id}
                        to={catalogDetailPath("project-models", cm.id)}
                        className="mono rounded-md border border-border bg-muted/40 px-1.5 py-0.5 text-[10px] text-foreground transition-colors hover:border-primary/40 hover:bg-accent"
                      >
                        {cm.slug}
                      </Link>
                    ))}
                    {models.length > 6 ? (
                      <Link
                        to={catalogPath("project-models", { project_id: projectId, model_type: mt })}
                        className="text-[10px] text-primary hover:underline"
                      >
                        +{models.length - 6}
                      </Link>
                    ) : null}
                  </div>
                ) : null}
              </div>
            );
          })}
        </div>

        {/* Unconfigured types collapsible shelf (edit mode) */}
        {mode === "edit" && !readOnly && activeTypes.length > 0 && unconfiguredTypes.length > 0 ? (
          <div className="rounded-xl border border-dashed border-border bg-muted/20 px-3 py-2">
            <button
              type="button"
              onClick={() => {
                setShowUnconfigured((v) => !v);
              }}
              className="flex w-full items-center justify-between text-xs text-muted-foreground hover:text-foreground"
            >
              <span className="flex items-center gap-1.5 font-medium">
                {showUnconfigured ? (
                  <ChevronDown className="size-3.5" />
                ) : (
                  <ChevronRight className="size-3.5" />
                )}
                <span>
                  {t("catalogExtras.endpoints.unconfiguredTypes", {
                    count: unconfiguredTypes.length,
                  })}
                </span>
              </span>
              <div className="flex items-center gap-1">
                {unconfiguredTypes.map((mt) => (
                  <span
                    key={mt}
                    className={cn("size-2 rounded-full opacity-60", MODEL_TYPE_META[mt].dotClass)}
                  />
                ))}
              </div>
            </button>

            {showUnconfigured ? (
              <div className="mt-2.5 space-y-1.5 border-t border-border pt-2.5">
                {unconfiguredTypes.map((mt) => {
                  const path = buildProjectEndpointPath(projectSlug, mt);
                  return (
                    <div
                      key={mt}
                      className="flex flex-wrap items-center justify-between gap-2 rounded-lg border border-border bg-background/60 px-2.5 py-1.5"
                    >
                      <div className="flex min-w-0 items-center gap-2">
                        <ModelTypeBadge type={mt} compact />
                        <code className="mono truncate text-[11px] text-muted-foreground">
                          POST {path}
                        </code>
                      </div>
                      <Button
                        type="button"
                        variant="outline"
                        size="sm"
                        className="h-6.5 gap-1 px-2 text-[11px]"
                        asChild
                      >
                        <Link
                          to={catalogPath("project-models", {
                            project_id: projectId,
                            model_type: mt,
                            new: "1",
                          })}
                        >
                          <Plus className="size-3" />
                          <span>{t("catalogExtras.endpoints.addModelForType")}</span>
                        </Link>
                      </Button>
                    </div>
                  );
                })}
              </div>
            ) : null}
          </div>
        ) : null}
      </div>

      {/* Allowed Model Types Whitelist Guard */}
      <div className="space-y-1.5 rounded-xl border border-border bg-background/50 p-3">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <Label className="flex items-center gap-1.5 text-xs font-medium text-muted-foreground">
            <Shield className="size-3.5" />
            <span>{t("catalogExtras.endpoints.allowedTypesLabel")}</span>
          </Label>
          <span className="text-[11px] text-muted-foreground">
            {allowedModelTypes.length === 0
              ? t("catalogExtras.endpoints.allAllowedHint")
              : t("catalogExtras.endpoints.restrictedCountHint", {
                  count: allowedModelTypes.length,
                })}
          </span>
        </div>
        <div className="flex flex-wrap gap-1.5 pt-0.5">
          <button
            type="button"
            onClick={() => {
              if (!readOnly) onChangeAllowedTypes([]);
            }}
            className={cn(
              "rounded-md border px-2 py-1 text-[11px] font-medium transition-colors",
              allowedModelTypes.length === 0
                ? "border-primary/40 bg-primary/10 text-primary"
                : "border-border bg-background text-muted-foreground hover:text-foreground",
            )}
          >
            {t("catalogExtras.modelTypes.all")}
          </button>
          {MODEL_TYPE_LIST.map((mt) => {
            const active = allowedModelTypes.includes(mt);
            const meta = MODEL_TYPE_META[mt];
            const Icon = meta.icon;
            return (
              <button
                key={mt}
                type="button"
                onClick={() => {
                  toggleAllowedType(mt);
                }}
                aria-pressed={active}
                disabled={readOnly}
                className={cn(
                  "inline-flex items-center gap-1 rounded-md border px-2 py-1 text-[11px] font-medium transition-colors",
                  active
                    ? meta.activeTabClass
                    : "border-border bg-background text-muted-foreground hover:text-foreground",
                  readOnly && "cursor-default",
                )}
              >
                <Icon className="size-3" />
                <span>{t(`catalogExtras.modelTypes.labels.${mt}` as never)}</span>
              </button>
            );
          })}
        </div>
      </div>
    </div>
  );
}
