import { useEffect, useMemo, useState } from "react";
import { useTranslation } from "react-i18next";
import {
  ArrowDown,
  ArrowUp,
  Code2,
  Gauge,
  ListOrdered,
  Plus,
  Scale,
  ShieldAlert,
  Sparkles,
  Trash2,
  Zap,
} from "lucide-react";
import { toast } from "sonner";
import { cn } from "@/lib/utils";
import { LobeIcon } from "@/components/lobe-icon";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { Switch } from "@/components/ui/switch";
import { listCatalog } from "../api";
import { MODEL_TYPE_META } from "../model-types";
import type {
  DeclarativeRouteConfig,
  DeclarativeRouteStrategy,
  DeclarativeRouteTarget,
  ModelType,
  ParentItem,
  ProjectModel,
  ProviderModel,
} from "../types";
import { ModelTypeBadge } from "./model-type-tabs";

interface RouteConfigEditorProps {
  modelType: ModelType | null;
  value: DeclarativeRouteConfig | null;
  hasRouteScript: boolean;
  onChange: (next: DeclarativeRouteConfig | null) => void;
  onExportScript?: (tsCode: string) => void;
}

const DEFAULT_CONFIG: DeclarativeRouteConfig = {
  match: {
    projects: [],
    callModels: [],
    requireModelTags: [],
    onlyWhenStream: null,
  },
  strategy: { kind: "priority" },
  targets: [],
  maxFallbacks: 3,
  rewriteResponseModel: true,
};

function generateOnRouteScript(
  modelType: ModelType | null,
  cfg: DeclarativeRouteConfig,
): string {
  const projects = cfg.match?.projects ?? [];
  const callModels = cfg.match?.callModels ?? [];
  const reqTags = cfg.match?.requireModelTags ?? [];
  const onlyStream = cfg.match?.onlyWhenStream;
  const strategy = cfg.strategy ?? { kind: "priority" };
  const targets = cfg.targets ?? [];
  const maxFallbacks = cfg.maxFallbacks ?? 3;
  const rewriteModel = cfg.rewriteResponseModel ?? true;

  const lines: string[] = [
    `// Exported from Linguist declarative route (${modelType ?? "global"})`,
    `export async function onRoute(ctx: RouteContext): Promise<RouteDecision | undefined> {`,
  ];

  if (modelType) {
    lines.push(`  if (ctx.request.modelType !== ${JSON.stringify(modelType)}) return undefined;`);
  }
  if (projects.length > 0 && !projects.includes("*")) {
    lines.push(
      `  const allowedProjects = ${JSON.stringify(projects)};`,
      `  if (!allowedProjects.includes(ctx.request.project.id) && !allowedProjects.includes(ctx.request.project.slug)) return undefined;`,
    );
  }
  if (callModels.length > 0 && !callModels.includes("*")) {
    lines.push(
      `  const callPatterns = ${JSON.stringify(callModels)};`,
      `  const cmMatch = callPatterns.some((p) => p.endsWith("*") ? ctx.request.callModel.slug.startsWith(p.slice(0, -1)) : (ctx.request.callModel.slug === p || ctx.request.callModel.id === p));`,
      `  if (!cmMatch) return undefined;`,
    );
  }
  if (typeof onlyStream === "boolean") {
    lines.push(`  if (ctx.request.isStream !== ${String(onlyStream)}) return undefined;`);
  }

  if (targets.length > 0) {
    lines.push(
      `  const desired = ${JSON.stringify(
        targets.map((t) => ({
          providerId: t.providerId,
          modelId: t.modelId,
          maxAttempts: t.maxAttempts ?? 1,
          ...(t.timeoutMs ? { timeoutMs: t.timeoutMs } : {}),
        })),
      )};`,
      `  const pool = desired`,
      `    .map((d) => ({ spec: d, cand: ctx.candidates.find((c) => c.provider.id === d.providerId && c.model.id === d.modelId) }))`,
      `    .filter((x): x is { spec: typeof desired[number]; cand: CandidateItem } => Boolean(x.cand));`,
    );
  } else {
    lines.push(
      `  const pool = ctx.candidates.map((cand) => ({ spec: { providerId: cand.provider.id, modelId: cand.model.id, maxAttempts: 1 }, cand }));`,
    );
  }

  if (reqTags.length > 0) {
    lines.push(
      `  const requiredTags = ${JSON.stringify(reqTags)};`,
      `  const tagged = pool.filter((x) => requiredTags.every((t) => x.cand.model.tags.includes(t)));`,
      `  if (tagged.length === 0) return undefined;`,
    );
  } else {
    lines.push(`  const tagged = pool;`, `  if (tagged.length === 0) return undefined;`);
  }

  if (strategy.kind === "lowestLatency") {
    const field = strategy.metric === "p95" ? "p95LatencyMs" : "avgLatencyMs";
    lines.push(
      `  tagged.sort((a, b) => (a.cand.metrics.${field} ?? 1e9) - (b.cand.metrics.${field} ?? 1e9));`,
    );
  } else if (strategy.kind === "fastestTps") {
    lines.push(
      `  tagged.sort((a, b) => (b.cand.metrics.avgDecodeTps ?? -1) - (a.cand.metrics.avgDecodeTps ?? -1));`,
    );
  } else if (strategy.kind === "lowestErrorRate") {
    lines.push(
      `  tagged.sort((a, b) => (a.cand.metrics.errorRate ?? 0) - (b.cand.metrics.errorRate ?? 0));`,
    );
  }

  lines.push(
    `  const [primary, ...rest] = tagged;`,
    `  return {`,
    `    kind: "selectRoute",`,
    `    target: primary.spec,`,
    `    fallbacks: rest.slice(0, ${maxFallbacks}).map((x) => x.spec),`,
    `    rewriteResponseModel: ${String(rewriteModel)},`,
    `    reason: "exported_declarative_${strategy.kind}",`,
    `  };`,
    `}`,
  );
  return lines.join("\n");
}

export function RouteConfigEditor({
  modelType,
  value,
  hasRouteScript,
  onChange,
  onExportScript,
}: RouteConfigEditorProps) {
  const { t } = useTranslation();
  const [projects, setProjects] = useState<ParentItem[]>([]);
  const [callModels, setCallModels] = useState<ProjectModel[]>([]);
  const [providerModels, setProviderModels] = useState<ProviderModel[]>([]);
  const [callModelInput, setCallModelInput] = useState("");
  const [tagInput, setTagInput] = useState("");
  const [selectedCandidateKey, setSelectedCandidateKey] = useState("");

  useEffect(() => {
    const controller = new AbortController();
    const pmQuery = modelType
      ? `page_size=100&model_type=${encodeURIComponent(modelType)}`
      : "page_size=100";
    void Promise.all([
      listCatalog("projects", "page_size=100", controller.signal),
      listCatalog("project-models", pmQuery, controller.signal),
      listCatalog("provider-models", pmQuery, controller.signal),
    ])
      .then(([projRes, cmRes, pmRes]) => {
        if (controller.signal.aborted) return;
        setProjects(projRes.items);
        setCallModels(cmRes.items);
        setProviderModels(pmRes.items);
      })
      .catch(() => {});
    return () => {
      controller.abort();
    };
  }, [modelType]);

  const enabled = value !== null;
  const cfg = value ?? DEFAULT_CONFIG;
  const match = cfg.match ?? {};
  const strategy: DeclarativeRouteStrategy = cfg.strategy ?? { kind: "priority" };
  const targets = useMemo(() => cfg.targets ?? [], [cfg.targets]);

  const candidateLookup = useMemo(() => {
    const map = new Map<string, ProviderModel>();
    for (const pm of providerModels) {
      map.set(`${pm.providerId}:${pm.id}`, pm);
    }
    return map;
  }, [providerModels]);

  const availableCandidates = useMemo(() => {
    const chosen = new Set(targets.map((x) => `${x.providerId}:${x.modelId}`));
    return providerModels.filter(
      (pm) => pm.enabled && !chosen.has(`${pm.providerId}:${pm.id}`),
    );
  }, [providerModels, targets]);

  const uniqueCallModelSlugs = useMemo(() => {
    const set = new Set<string>();
    const selectedProjects = new Set(match.projects ?? []);
    for (const cm of callModels) {
      if (
        selectedProjects.size === 0 ||
        selectedProjects.has("*") ||
        selectedProjects.has(cm.projectId) ||
        selectedProjects.has(cm.projectSlug)
      ) {
        set.add(cm.slug);
      }
    }
    return Array.from(set).sort();
  }, [callModels, match.projects]);

  function updateConfig(patch: Partial<DeclarativeRouteConfig>) {
    onChange({
      ...cfg,
      ...patch,
    });
  }

  function toggleProject(slugOrId: string) {
    const current = new Set(match.projects ?? []);
    if (current.has(slugOrId)) current.delete(slugOrId);
    else current.add(slugOrId);
    updateConfig({ match: { ...match, projects: Array.from(current) } });
  }

  function addCallModelPattern(raw: string) {
    const trimmed = raw.trim();
    if (!trimmed) return;
    const current = match.callModels ?? [];
    if (current.includes(trimmed)) return;
    updateConfig({ match: { ...match, callModels: [...current, trimmed] } });
    setCallModelInput("");
  }

  function removeCallModelPattern(pat: string) {
    updateConfig({
      match: {
        ...match,
        callModels: (match.callModels ?? []).filter((p) => p !== pat),
      },
    });
  }

  function addRequiredTag(raw: string) {
    const trimmed = raw.trim();
    if (!trimmed) return;
    const current = match.requireModelTags ?? [];
    if (current.includes(trimmed)) return;
    updateConfig({ match: { ...match, requireModelTags: [...current, trimmed] } });
    setTagInput("");
  }

  function addTarget(key: string) {
    const pm = candidateLookup.get(key);
    if (!pm) return;
    const next: DeclarativeRouteTarget = {
      providerId: pm.providerId,
      modelId: pm.id,
      maxAttempts: 1,
      weight: 100,
    };
    updateConfig({ targets: [...targets, next] });
    setSelectedCandidateKey("");
  }

  function updateTarget(idx: number, patch: Partial<DeclarativeRouteTarget>) {
    updateConfig({
      targets: targets.map((tItem, i) => (i === idx ? { ...tItem, ...patch } : tItem)),
    });
  }

  function moveTarget(idx: number, delta: -1 | 1) {
    const nextIdx = idx + delta;
    if (nextIdx < 0 || nextIdx >= targets.length) return;
    const copy = [...targets];
    const [item] = copy.splice(idx, 1);
    if (!item) return;
    copy.splice(nextIdx, 0, item);
    updateConfig({ targets: copy });
  }

  function removeTarget(idx: number) {
    updateConfig({ targets: targets.filter((_, i) => i !== idx) });
  }

  const strategies: Array<{
    kind: DeclarativeRouteStrategy["kind"];
    icon: typeof ListOrdered;
    title: string;
    desc: string;
  }> = [
    {
      kind: "priority",
      icon: ListOrdered,
      title: t("catalogExtras.routeConfig.strategies.priority"),
      desc: t("catalogExtras.routeConfig.strategies.priorityDesc"),
    },
    {
      kind: "lowestLatency",
      icon: Gauge,
      title: t("catalogExtras.routeConfig.strategies.lowestLatency"),
      desc: t("catalogExtras.routeConfig.strategies.lowestLatencyDesc"),
    },
    {
      kind: "fastestTps",
      icon: Zap,
      title: t("catalogExtras.routeConfig.strategies.fastestTps"),
      desc: t("catalogExtras.routeConfig.strategies.fastestTpsDesc"),
    },
    {
      kind: "lowestErrorRate",
      icon: ShieldAlert,
      title: t("catalogExtras.routeConfig.strategies.lowestErrorRate"),
      desc: t("catalogExtras.routeConfig.strategies.lowestErrorRateDesc"),
    },
    {
      kind: "weighted",
      icon: Scale,
      title: t("catalogExtras.routeConfig.strategies.weighted"),
      desc: t("catalogExtras.routeConfig.strategies.weightedDesc"),
    },
  ];

  return (
    <section className="space-y-4 rounded-xl border border-border/80 bg-card/40 p-4">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div className="space-y-0.5">
          <div className="flex items-center gap-2">
            <Sparkles className="size-4 text-primary" />
            <span className="text-xs font-semibold text-foreground">
              {t("catalogExtras.routeConfig.title")}
            </span>
            <Badge
              variant="outline"
              className="border-emerald-500/30 bg-emerald-500/10 px-1.5 py-0 text-[10px] font-medium text-emerald-700 dark:text-emerald-300"
            >
              {t("catalogExtras.routeConfig.zeroVmBadge")}
            </Badge>
          </div>
          <p className="text-[11px] text-muted-foreground">
            {hasRouteScript
              ? t("catalogExtras.routeConfig.hybridHint")
              : t("catalogExtras.routeConfig.desc")}
          </p>
        </div>

        <div className="flex items-center gap-2">
          {enabled && onExportScript ? (
            <Button
              type="button"
              variant="outline"
              size="sm"
              className="h-7 gap-1.5 px-2.5 text-xs"
              onClick={() => {
                onExportScript(generateOnRouteScript(modelType, cfg));
                toast.success(t("catalogExtras.routeConfig.exportedToast"));
              }}
            >
              <Code2 className="size-3.5" />
              <span>{t("catalogExtras.routeConfig.exportScript")}</span>
            </Button>
          ) : null}
          <Switch
            checked={enabled}
            aria-label={t("catalogExtras.routeConfig.enableAria")}
            onCheckedChange={(checked) => {
              onChange(checked ? { ...DEFAULT_CONFIG } : null);
            }}
          />
        </div>
      </div>

      {enabled ? (
        <div className="space-y-4 border-t border-border/70 pt-3.5">
          {/* 1. Match Conditions */}
          <div className="space-y-3">
            <div className="text-xs font-semibold text-foreground">
              {t("catalogExtras.routeConfig.matchTitle")}
            </div>

            {/* Projects filter */}
            <div className="space-y-1.5">
              <Label className="text-[11px] text-muted-foreground">
                {t("catalogExtras.routeConfig.projectsLabel")}
              </Label>
              <div className="flex flex-wrap gap-1.5">
                <button
                  type="button"
                  onClick={() => {
                    updateConfig({ match: { ...match, projects: [] } });
                  }}
                  className={cn(
                    "inline-flex items-center rounded-md border px-2 py-1 text-xs transition-colors",
                    (match.projects ?? []).length === 0
                      ? "border-primary/40 bg-primary/10 font-medium text-primary"
                      : "border-border/70 bg-background/70 text-muted-foreground hover:text-foreground",
                  )}
                >
                  {t("catalogExtras.routeConfig.anyProject")}
                </button>
                {projects.map((p) => {
                  const active = (match.projects ?? []).includes(p.slug) || (match.projects ?? []).includes(p.id);
                  return (
                    <button
                      key={p.id}
                      type="button"
                      onClick={() => {
                        toggleProject(p.slug);
                      }}
                      className={cn(
                        "inline-flex items-center gap-1.5 rounded-md border px-2 py-1 text-xs transition-colors",
                        active
                          ? "border-primary/40 bg-primary/10 font-medium text-primary"
                          : "border-border/70 bg-background/70 text-foreground hover:border-primary/30",
                      )}
                    >
                      <LobeIcon slug={p.icon} label={p.name || p.slug} size={14} />
                      <span>{p.name || p.slug}</span>
                    </button>
                  );
                })}
              </div>
            </div>

            {/* Call models pattern */}
            <div className="space-y-1.5">
              <Label className="text-[11px] text-muted-foreground">
                {t("catalogExtras.routeConfig.callModelsLabel")}
              </Label>
              <div className="flex gap-2">
                <Input
                  value={callModelInput}
                  onChange={(e) => {
                    setCallModelInput(e.target.value);
                  }}
                  onKeyDown={(e) => {
                    if (e.key === "Enter") {
                      e.preventDefault();
                      addCallModelPattern(callModelInput);
                    }
                  }}
                  placeholder={t("catalogExtras.routeConfig.callModelsPlaceholder")}
                  className="mono h-8 flex-1 text-xs"
                />
                <Button
                  type="button"
                  variant="outline"
                  size="sm"
                  className="h-8 px-2.5 text-xs"
                  onClick={() => {
                    addCallModelPattern(callModelInput);
                  }}
                >
                  <Plus className="size-3.5" />
                </Button>
              </div>

              {(match.callModels ?? []).length > 0 ? (
                <div className="flex flex-wrap gap-1.5 pt-0.5">
                  {(match.callModels ?? []).map((pat) => (
                    <Badge key={pat} variant="secondary" className="mono gap-1 pe-1 text-[11px]">
                      <span>{pat}</span>
                      <button
                        type="button"
                        className="rounded-sm p-0.5 hover:bg-muted"
                        onClick={() => {
                          removeCallModelPattern(pat);
                        }}
                      >
                        <Trash2 className="size-2.5" />
                      </button>
                    </Badge>
                  ))}
                </div>
              ) : null}

              {uniqueCallModelSlugs.length > 0 ? (
                <div className="flex flex-wrap items-center gap-1 pt-0.5">
                  <span className="text-[10px] text-muted-foreground">
                    {t("catalogExtras.routeConfig.quickPick")}:
                  </span>
                  {uniqueCallModelSlugs.slice(0, 8).map((slug) => {
                    const already = (match.callModels ?? []).includes(slug);
                    return (
                      <button
                        key={slug}
                        type="button"
                        disabled={already}
                        onClick={() => {
                          addCallModelPattern(slug);
                        }}
                        className={cn(
                          "mono rounded border px-1.5 py-0.5 text-[10px] transition-colors",
                          already
                            ? "border-primary/30 bg-primary/10 text-primary opacity-60"
                            : "border-border/70 bg-background/70 text-muted-foreground hover:border-primary/40 hover:text-foreground",
                        )}
                      >
                        + {slug}
                      </button>
                    );
                  })}
                </div>
              ) : null}
            </div>

            {/* Required tags & stream filter */}
            <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
              <div className="space-y-1.5">
                <Label className="text-[11px] text-muted-foreground">
                  {t("catalogExtras.routeConfig.requireTagsLabel")}
                </Label>
                <div className="flex gap-1.5">
                  <Input
                    value={tagInput}
                    onChange={(e) => {
                      setTagInput(e.target.value);
                    }}
                    onKeyDown={(e) => {
                      if (e.key === "Enter") {
                        e.preventDefault();
                        addRequiredTag(tagInput);
                      }
                    }}
                    placeholder="tools, vision, fast..."
                    className="mono h-8 flex-1 text-xs"
                  />
                  <Button
                    type="button"
                    variant="outline"
                    size="sm"
                    className="h-8 px-2"
                    onClick={() => {
                      addRequiredTag(tagInput);
                    }}
                  >
                    <Plus className="size-3.5" />
                  </Button>
                </div>
                {(match.requireModelTags ?? []).length > 0 ? (
                  <div className="flex flex-wrap gap-1">
                    {(match.requireModelTags ?? []).map((tag) => (
                      <Badge key={tag} variant="outline" className="mono gap-1 pe-1 text-[10px]">
                        <span>{tag}</span>
                        <button
                          type="button"
                          onClick={() => {
                            updateConfig({
                              match: {
                                ...match,
                                requireModelTags: (match.requireModelTags ?? []).filter(
                                  (x) => x !== tag,
                                ),
                              },
                            });
                          }}
                        >
                          <Trash2 className="size-2.5" />
                        </button>
                      </Badge>
                    ))}
                  </div>
                ) : null}
              </div>

              {!modelType || MODEL_TYPE_META[modelType].allowsStreaming ? (
                <div className="space-y-1.5">
                  <Label className="text-[11px] text-muted-foreground">
                    {t("catalogExtras.routeConfig.streamFilterLabel")}
                  </Label>
                  <div className="inline-flex h-8 w-full items-center rounded-lg border border-border/80 bg-muted/30 p-0.5">
                    {(
                      [
                        { val: null, label: t("catalogExtras.routeConfig.streamAny") },
                        { val: true, label: t("catalogExtras.routeConfig.streamOnly") },
                        { val: false, label: t("catalogExtras.routeConfig.nonStreamOnly") },
                      ] as const
                    ).map((opt) => {
                      const active = (match.onlyWhenStream ?? null) === opt.val;
                      return (
                        <button
                          key={String(opt.val)}
                          type="button"
                          onClick={() => {
                            updateConfig({ match: { ...match, onlyWhenStream: opt.val } });
                          }}
                          className={cn(
                            "h-7 flex-1 rounded-md px-2 text-[11px] font-medium transition-colors",
                            active
                              ? "bg-background text-foreground shadow-xs"
                              : "text-muted-foreground hover:text-foreground",
                          )}
                        >
                          {opt.label}
                        </button>
                      );
                    })}
                  </div>
                </div>
              ) : null}
            </div>
          </div>

          {/* 2. Strategy Selection */}
          <div className="space-y-2">
            <div className="flex items-center justify-between gap-2">
              <div className="text-xs font-semibold text-foreground">
                {t("catalogExtras.routeConfig.strategyTitle")}
              </div>
              {strategy.kind === "lowestLatency" ? (
                <div className="inline-flex items-center rounded-md border border-border/80 bg-muted/30 p-0.5 text-[11px]">
                  {(["avg", "p95"] as const).map((m) => (
                    <button
                      key={m}
                      type="button"
                      onClick={() => {
                        updateConfig({ strategy: { kind: "lowestLatency", metric: m } });
                      }}
                      className={cn(
                        "rounded px-2 py-0.5 font-medium uppercase",
                        (strategy.metric ?? "avg") === m
                          ? "bg-background text-foreground shadow-xs"
                          : "text-muted-foreground",
                      )}
                    >
                      {m}
                    </button>
                  ))}
                </div>
              ) : null}
            </div>

            <div className="grid grid-cols-2 gap-2 sm:grid-cols-3 lg:grid-cols-5">
              {strategies.map((s) => {
                const Icon = s.icon;
                const active = strategy.kind === s.kind;
                return (
                  <button
                    key={s.kind}
                    type="button"
                    onClick={() => {
                      updateConfig({
                        strategy:
                          s.kind === "lowestLatency"
                            ? { kind: "lowestLatency", metric: "avg" }
                            : { kind: s.kind },
                      });
                    }}
                    className={cn(
                      "flex flex-col items-start gap-1 rounded-lg border p-2 text-start transition-all",
                      active
                        ? "border-primary/50 bg-primary/10 text-primary shadow-xs"
                        : "border-border/75 bg-background/70 text-foreground hover:border-primary/30 hover:bg-accent/40",
                    )}
                  >
                    <div className="flex items-center gap-1.5 text-xs font-medium">
                      <Icon className="size-3.5 shrink-0" />
                      <span className="truncate">{s.title}</span>
                    </div>
                    <span className="line-clamp-2 text-[10px] leading-snug text-muted-foreground">
                      {s.desc}
                    </span>
                  </button>
                );
              })}
            </div>
          </div>

          {/* 3. Candidate Targets */}
          <div className="space-y-2">
            <div className="flex flex-wrap items-center justify-between gap-2">
              <div className="flex items-center gap-2">
                <span className="text-xs font-semibold text-foreground">
                  {t("catalogExtras.routeConfig.targetsTitle")}
                </span>
                {modelType ? <ModelTypeBadge type={modelType} compact /> : null}
              </div>
              <span className="text-[11px] text-muted-foreground">
                {t("catalogExtras.routeConfig.targetsHint")}
              </span>
            </div>

            <div className="flex items-center gap-2">
              <select
                value={selectedCandidateKey}
                onChange={(e) => {
                  const val = e.target.value;
                  if (val) addTarget(val);
                  else setSelectedCandidateKey("");
                }}
                className="h-9 min-w-0 flex-1 rounded-lg border border-input bg-background/85 px-2.5 text-xs text-foreground focus:border-ring focus:outline-none"
              >
                <option value="">
                  {availableCandidates.length > 0
                    ? t("catalogExtras.routeConfig.addTargetPlaceholder", {
                        count: availableCandidates.length,
                      })
                    : t("catalogExtras.routeConfig.noMoreTargets")}
                </option>
                {availableCandidates.map((pm) => (
                  <option key={`${pm.providerId}:${pm.id}`} value={`${pm.providerId}:${pm.id}`}>
                    [{pm.modelType.toUpperCase()}] {pm.providerName || pm.providerSlug} /{" "}
                    {pm.name || pm.slug} ({pm.slug})
                  </option>
                ))}
              </select>
            </div>

            {targets.length === 0 ? (
              <div className="rounded-lg border border-dashed border-border/80 bg-background/40 px-3 py-2.5 text-xs text-muted-foreground">
                {t("catalogExtras.routeConfig.emptyTargetsAutoPool")}
              </div>
            ) : (
              <div className="space-y-1.5">
                {targets.map((target, idx) => {
                  const pm = candidateLookup.get(`${target.providerId}:${target.modelId}`);
                  return (
                    <div
                      key={`${target.providerId}:${target.modelId}:${idx}`}
                      className="flex flex-wrap items-center gap-2 rounded-lg border border-border/75 bg-background/80 px-2.5 py-2"
                    >
                      <Badge
                        variant={idx === 0 ? "default" : "secondary"}
                        className="shrink-0 px-1.5 py-0 text-[10px]"
                      >
                        {idx === 0
                          ? t("catalogExtras.routeConfig.primary")
                          : t("catalogExtras.routeConfig.fallbackN", { index: idx })}
                      </Badge>

                      <div className="flex min-w-0 flex-1 items-center gap-2">
                        {pm ? (
                          <LobeIcon
                            slug={pm.icon || pm.providerIcon}
                            label={pm.name || pm.slug}
                            size={18}
                          />
                        ) : null}
                        <div className="min-w-0">
                          <div className="truncate text-xs font-medium text-foreground">
                            {pm ? `${pm.providerName} / ${pm.name}` : `${target.providerId} / ${target.modelId}`}
                          </div>
                          <div className="mono truncate text-[10px] text-muted-foreground">
                            {pm ? pm.slug : target.modelId}
                          </div>
                        </div>
                      </div>

                      <div className="flex items-center gap-1.5">
                        <label className="flex items-center gap-1 text-[10px] text-muted-foreground">
                          <span>{t("catalogExtras.routeConfig.attempts")}</span>
                          <Input
                            type="number"
                            min={1}
                            max={5}
                            value={target.maxAttempts ?? 1}
                            onChange={(e) => {
                              const n = Math.max(1, Math.min(5, Number(e.target.value) || 1));
                              updateTarget(idx, { maxAttempts: n });
                            }}
                            className="mono h-7 w-12 px-1.5 text-center text-xs"
                          />
                        </label>

                        <label className="flex items-center gap-1 text-[10px] text-muted-foreground">
                          <span>ms</span>
                          <Input
                            type="number"
                            min={100}
                            max={600000}
                            step={500}
                            placeholder="auto"
                            value={target.timeoutMs ?? ""}
                            onChange={(e) => {
                              const raw = e.target.value.trim();
                              updateTarget(idx, {
                                timeoutMs: raw ? Math.max(100, Number(raw) || 1000) : null,
                              });
                            }}
                            className="mono h-7 w-18 px-1.5 text-xs"
                          />
                        </label>

                        {strategy.kind === "weighted" ? (
                          <label className="flex items-center gap-1 text-[10px] text-muted-foreground">
                            <span>{t("catalogExtras.routeConfig.weight")}</span>
                            <Input
                              type="number"
                              min={0}
                              max={10000}
                              value={target.weight ?? 100}
                              onChange={(e) => {
                                updateTarget(idx, {
                                  weight: Math.max(0, Math.min(10000, Number(e.target.value) || 0)),
                                });
                              }}
                              className="mono h-7 w-16 px-1.5 text-xs"
                            />
                          </label>
                        ) : null}

                        <Button
                          type="button"
                          variant="ghost"
                          size="icon"
                          className="size-7"
                          disabled={idx === 0}
                          onClick={() => {
                            moveTarget(idx, -1);
                          }}
                        >
                          <ArrowUp className="size-3.5" />
                        </Button>
                        <Button
                          type="button"
                          variant="ghost"
                          size="icon"
                          className="size-7"
                          disabled={idx === targets.length - 1}
                          onClick={() => {
                            moveTarget(idx, 1);
                          }}
                        >
                          <ArrowDown className="size-3.5" />
                        </Button>
                        <Button
                          type="button"
                          variant="ghost"
                          size="icon"
                          className="size-7 text-destructive hover:text-destructive"
                          onClick={() => {
                            removeTarget(idx);
                          }}
                        >
                          <Trash2 className="size-3.5" />
                        </Button>
                      </div>
                    </div>
                  );
                })}
              </div>
            )}
          </div>

          {/* 4. Options Footer */}
          <div className="flex flex-wrap items-center justify-between gap-3 border-t border-border/60 pt-3">
            <label className="flex items-center gap-2 text-xs text-muted-foreground">
              <span>{t("catalogExtras.routeConfig.maxFallbacks")}</span>
              <Input
                type="number"
                min={0}
                max={10}
                value={cfg.maxFallbacks ?? 3}
                onChange={(e) => {
                  updateConfig({
                    maxFallbacks: Math.max(0, Math.min(10, Number(e.target.value) || 0)),
                  });
                }}
                className="mono h-7 w-14 px-2 text-center text-xs"
              />
            </label>

            <label className="flex cursor-pointer items-center gap-2 text-xs text-foreground select-none">
              <Switch
                size="sm"
                checked={cfg.rewriteResponseModel ?? true}
                onCheckedChange={(checked) => {
                  updateConfig({ rewriteResponseModel: checked });
                }}
              />
              <span>{t("catalogExtras.routeConfig.rewriteResponseModel")}</span>
            </label>
          </div>
        </div>
      ) : null}
    </section>
  );
}
