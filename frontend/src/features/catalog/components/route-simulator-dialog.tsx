import { useEffect, useMemo, useState } from "react";
import { useTranslation } from "react-i18next";
import {
  AlertTriangle,
  Braces,
  Check,
  CheckCircle2,
  ChevronDown,
  ChevronRight,
  Copy,
  FlaskConical,
  Loader2,
  Play,
  RotateCcw,
  SkipForward,
  XCircle,
} from "lucide-react";
import { toast } from "sonner";
import { useAuth } from "@/context/auth-provider";
import { cn } from "@/lib/utils";
import { LobeIcon } from "@/components/lobe-icon";
import {
  SearchableSelect,
  type SearchableSelectOption,
} from "@/components/searchable-select";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Label } from "@/components/ui/label";
import {
  Sheet,
  SheetContent,
  SheetDescription,
  SheetHeader,
  SheetTitle,
} from "@/components/ui/sheet";
import { Textarea } from "@/components/ui/textarea";
import { catalogErrorMessage, listCatalog, simulateRoute } from "../api";
import {
  buildProjectEndpointPath,
  buildProjectEndpointUrl,
  MODEL_TYPE_META,
  normalizeModelType,
} from "../model-types";
import type {
  ModelType,
  ParentItem,
  ProjectModel,
  RouteSimulationResult,
} from "../types";
import { ModelTypeBadge } from "./model-type-tabs";

interface RouteSimulatorDialogProps {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  defaultModelType?: ModelType;
}

function AttemptPreviewCard({
  preview,
  index,
  onCopyUrl,
  copiedUrl,
}: {
  preview: RouteSimulationResult["attemptPreviews"][number];
  index: number;
  onCopyUrl: () => void;
  copiedUrl: boolean;
}) {
  const { t } = useTranslation();
  const [bodyExpanded, setBodyExpanded] = useState(index === 0);
  const isPrimary = preview.role === "primary";

  return (
    <div
      className={cn(
        "overflow-hidden rounded-xl border bg-card/60 shadow-xs",
        isPrimary ? "border-primary/35" : "border-border/80",
      )}
    >
      <div className="flex flex-wrap items-center justify-between gap-2 border-b border-border/60 bg-muted/20 px-3.5 py-2.5">
        <div className="flex min-w-0 items-center gap-2">
          <Badge
            variant={isPrimary ? "default" : "secondary"}
            className="shrink-0 px-2 py-0 text-[10px]"
          >
            {isPrimary
              ? t("catalogExtras.simulator.primary")
              : t("catalogExtras.simulator.fallbackN", { index })}
          </Badge>
          <span className="truncate text-xs font-semibold text-foreground">
            {preview.providerName}
            <span className="mx-1 text-muted-foreground">/</span>
            <span className="mono font-medium">{preview.modelName}</span>
          </span>
        </div>
        <div className="flex shrink-0 items-center gap-1.5">
          {preview.maxAttempts ? (
            <Badge variant="outline" className="mono h-5 px-1.5 text-[10px] font-normal">
              ×{preview.maxAttempts}
            </Badge>
          ) : null}
          {preview.timeoutMs ? (
            <Badge variant="outline" className="mono h-5 px-1.5 text-[10px] font-normal">
              {preview.timeoutMs}ms
            </Badge>
          ) : null}
        </div>
      </div>

      <div className="space-y-2.5 p-3.5">
        {preview.url ? (
          <div className="flex items-center justify-between gap-2 rounded-lg border border-border/70 bg-background/80 px-2.5 py-1.5">
            <div className="flex min-w-0 items-center gap-2">
              <span className="mono shrink-0 text-[10px] font-semibold text-primary">POST</span>
              <code className="mono truncate text-[11px] text-foreground">{preview.url}</code>
            </div>
            <Button
              type="button"
              variant="ghost"
              size="icon"
              className="size-6 shrink-0 text-muted-foreground hover:text-foreground"
              onClick={onCopyUrl}
            >
              {copiedUrl ? <Check className="size-3 text-emerald-500" /> : <Copy className="size-3" />}
            </Button>
          </div>
        ) : null}

        {preview.error ? (
          <div className="rounded-lg border border-destructive/35 bg-destructive/10 px-3 py-2 text-xs text-destructive">
            {preview.error}
          </div>
        ) : preview.rejected ? (
          <div className="rounded-lg border border-destructive/35 bg-destructive/10 px-3 py-2 text-xs text-destructive">
            <span className="mono font-semibold">HTTP {preview.rejected.statusCode}</span>
            <span className="mx-1.5">·</span>
            <span>{preview.rejected.message}</span>
          </div>
        ) : preview.body ? (
          <div className="overflow-hidden rounded-lg border border-border/70 bg-zinc-950/95 text-zinc-100 dark:bg-zinc-900/90">
            <button
              type="button"
              onClick={() => {
                setBodyExpanded((v) => !v);
              }}
              className="flex w-full items-center justify-between px-3 py-1.5 text-[11px] font-medium text-zinc-300 transition-colors hover:bg-white/5 hover:text-white"
            >
              <span className="inline-flex items-center gap-1.5">
                {bodyExpanded ? <ChevronDown className="size-3.5" /> : <ChevronRight className="size-3.5" />}
                <span>{t("catalogExtras.simulator.requestBody")}</span>
              </span>
              <span className="mono text-[10px] text-zinc-400">JSON</span>
            </button>
            {bodyExpanded ? (
              <pre className="mono max-h-48 overflow-auto border-t border-white/10 p-3 text-[11px] leading-relaxed">
                {JSON.stringify(preview.body, null, 2)}
              </pre>
            ) : null}
          </div>
        ) : null}
      </div>
    </div>
  );
}

export function RouteSimulatorDialog({
  open,
  onOpenChange,
  defaultModelType,
}: RouteSimulatorDialogProps) {
  const { t } = useTranslation();
  const { csrfToken } = useAuth();
  const [projects, setProjects] = useState<ParentItem[]>([]);
  const [callModels, setCallModels] = useState<ProjectModel[]>([]);
  const [loadingCatalog, setLoadingCatalog] = useState(false);
  const [projectId, setProjectId] = useState("");
  const [callModelId, setCallModelId] = useState("");
  const [bodyText, setBodyText] = useState("");
  const [jsonError, setJsonError] = useState("");
  const [running, setRunning] = useState(false);
  const [copiedId, setCopiedId] = useState<string | null>(null);
  const [result, setResult] = useState<RouteSimulationResult | null>(null);

  useEffect(() => {
    if (!open) return;
    const controller = new AbortController();
    setLoadingCatalog(true);
    void Promise.all([
      listCatalog("projects", "page_size=100", controller.signal),
      listCatalog("project-models", "page_size=100", controller.signal),
    ])
      .then(([projRes, cmRes]) => {
        if (controller.signal.aborted) return;
        setProjects(projRes.items);
        setCallModels(cmRes.items);
        if (!projectId && projRes.items.length > 0) {
          const preferredCm = defaultModelType
            ? cmRes.items.find((c) => c.modelType === defaultModelType && c.enabled)
            : cmRes.items.find((c) => c.enabled);
          const initialProject = preferredCm?.projectId ?? projRes.items[0]?.id ?? "";
          setProjectId(initialProject);
          if (preferredCm) {
            setCallModelId(preferredCm.id);
            const mt = normalizeModelType(preferredCm.modelType);
            setBodyText(JSON.stringify(MODEL_TYPE_META[mt].sampleBody(preferredCm.slug), null, 2));
            setJsonError("");
          }
        }
      })
      .catch(() => {})
      .finally(() => {
        if (!controller.signal.aborted) setLoadingCatalog(false);
      });
    return () => {
      controller.abort();
    };
  }, [open, defaultModelType, projectId]);

  const projectCallModels = useMemo(
    () => callModels.filter((cm) => cm.projectId === projectId),
    [callModels, projectId],
  );

  const selectedProject = useMemo(
    () => projects.find((p) => p.id === projectId) ?? null,
    [projects, projectId],
  );
  const selectedCallModel = useMemo(
    () => projectCallModels.find((cm) => cm.id === callModelId) ?? null,
    [projectCallModels, callModelId],
  );

  const projectOptions = useMemo<SearchableSelectOption[]>(
    () =>
      projects.map((p) => ({
        value: p.id,
        label: p.name || p.slug,
        sublabel: p.slug,
        icon: <LobeIcon slug={p.icon} label={p.name || p.slug} size={18} />,
        badge: !p.enabled ? (
          <Badge variant="outline" className="px-1.5 py-0 text-[10px] text-muted-foreground">
            {t("common.disabled")}
          </Badge>
        ) : undefined,
      })),
    [projects, t],
  );

  const modelOptions = useMemo<SearchableSelectOption[]>(
    () =>
      projectCallModels.map((cm) => ({
        value: cm.id,
        label: cm.name || cm.slug,
        sublabel: cm.slug,
        searchText: cm.modelType,
        icon: <LobeIcon slug={cm.icon} label={cm.name || cm.slug} size={18} />,
        badge: <ModelTypeBadge type={cm.modelType} compact />,
      })),
    [projectCallModels],
  );

  function applySample(cm: ProjectModel | null) {
    if (!cm) {
      setBodyText("{}");
    } else {
      const mt = normalizeModelType(cm.modelType);
      setBodyText(JSON.stringify(MODEL_TYPE_META[mt].sampleBody(cm.slug), null, 2));
    }
    setJsonError("");
  }

  function selectProject(nextProjectId: string) {
    setProjectId(nextProjectId);
    setResult(null);
    const matching = callModels.filter((cm) => cm.projectId === nextProjectId);
    const preferred =
      (defaultModelType ? matching.find((c) => c.modelType === defaultModelType) : null) ??
      matching[0] ??
      null;
    setCallModelId(preferred?.id ?? "");
    applySample(preferred);
  }

  function selectCallModel(nextCmId: string) {
    setCallModelId(nextCmId);
    setResult(null);
    const cm = projectCallModels.find((c) => c.id === nextCmId) ?? null;
    applySample(cm);
  }

  function formatBodyJson() {
    try {
      const parsed: unknown = JSON.parse(bodyText || "{}");
      setBodyText(JSON.stringify(parsed, null, 2));
      setJsonError("");
    } catch {
      setJsonError(t("catalogExtras.simulator.errInvalidJson"));
    }
  }

  function copyValue(id: string, value: string) {
    void navigator.clipboard.writeText(value);
    setCopiedId(id);
    toast.success(t("common.copied"));
    window.setTimeout(() => {
      setCopiedId((cur) => (cur === id ? null : cur));
    }, 1500);
  }

  async function runSimulation() {
    if (!projectId || !callModelId) {
      toast.error(t("catalogExtras.simulator.errSelectTarget"));
      return;
    }
    let parsedBody: Record<string, unknown>;
    try {
      const parsed: unknown = JSON.parse(bodyText || "{}");
      if (typeof parsed !== "object" || parsed === null || Array.isArray(parsed)) {
        throw new Error("Body must be a JSON object");
      }
      parsedBody = parsed as Record<string, unknown>;
      setJsonError("");
    } catch {
      setJsonError(t("catalogExtras.simulator.errInvalidJson"));
      toast.error(t("catalogExtras.simulator.errInvalidJson"));
      return;
    }

    setRunning(true);
    try {
      const res = await simulateRoute(
        {
          projectId,
          callModelId,
          modelType: selectedCallModel?.modelType,
          body: parsedBody,
        },
        csrfToken,
      );
      setResult(res);
    } catch (err) {
      toast.error(catalogErrorMessage(err));
    } finally {
      setRunning(false);
    }
  }

  const effectiveType: ModelType = normalizeModelType(selectedCallModel?.modelType);
  const endpointPath = selectedProject
    ? buildProjectEndpointPath(selectedProject.slug, effectiveType)
    : "/model/{project}/v1/...";
  const endpointUrl = selectedProject
    ? buildProjectEndpointUrl(selectedProject.slug, effectiveType)
    : "";

  return (
    <Sheet open={open} onOpenChange={onOpenChange}>
      <SheetContent
        side="right"
        className="flex h-full w-full flex-col gap-0 p-0 sm:max-w-xl md:max-w-[640px]"
      >
        <SheetHeader className="border-b border-border/75 px-5 py-4 text-start">
          <div className="flex items-center gap-3 pe-8">
            <div className="flex size-9 shrink-0 items-center justify-center rounded-xl border border-primary/25 bg-primary/10 text-primary">
              <FlaskConical className="size-4.5" />
            </div>
            <div className="min-w-0 flex-1">
              <SheetTitle className="text-base font-semibold tracking-tight">
                {t("catalogExtras.simulator.title")}
              </SheetTitle>
              <SheetDescription className="text-xs">
                {t("catalogExtras.simulator.desc")}
              </SheetDescription>
            </div>
          </div>
        </SheetHeader>

        <div className="min-h-0 flex-1 space-y-5 overflow-y-auto px-5 py-5">
          {/* Request Configuration Section */}
          <section className="space-y-3.5 rounded-xl border border-border/80 bg-card/50 p-4 shadow-xs">
            <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
              <div className="space-y-1.5">
                <Label htmlFor="sim-project" className="text-xs font-medium text-muted-foreground">
                  {t("catalogExtras.simulator.project")}
                </Label>
                <SearchableSelect
                  id="sim-project"
                  ariaLabel={t("catalogExtras.simulator.project")}
                  value={projectId}
                  options={projectOptions}
                  onSelect={selectProject}
                  placeholder={t("catalogExtras.simulator.selectProject")}
                  searchPlaceholder={t("quickConnect.searchPlaceholder")}
                  emptyText={t("quickConnect.emptyOptions")}
                  loading={loadingCatalog}
                />
              </div>

              <div className="space-y-1.5">
                <Label htmlFor="sim-model" className="text-xs font-medium text-muted-foreground">
                  {t("catalogExtras.simulator.callModel")}
                </Label>
                <SearchableSelect
                  id="sim-model"
                  ariaLabel={t("catalogExtras.simulator.callModel")}
                  value={callModelId}
                  options={modelOptions}
                  onSelect={selectCallModel}
                  placeholder={t("catalogExtras.simulator.selectCallModel")}
                  searchPlaceholder={t("quickConnect.searchPlaceholder")}
                  emptyText={t("quickConnect.model.noModels")}
                  loading={loadingCatalog}
                  disabled={!projectId}
                />
              </div>
            </div>

            <div className="flex flex-wrap items-center justify-between gap-2 rounded-lg border border-border/75 bg-background/75 px-3 py-2">
              <div className="flex min-w-0 items-center gap-2">
                <Badge variant="outline" className="mono shrink-0 px-1.5 py-0 text-[10px] font-semibold text-primary">
                  POST
                </Badge>
                <code className="mono truncate text-xs text-foreground">{endpointPath}</code>
              </div>
              <div className="flex shrink-0 items-center gap-1.5">
                {selectedCallModel ? <ModelTypeBadge type={selectedCallModel.modelType} compact /> : null}
                {endpointUrl ? (
                  <Button
                    type="button"
                    variant="ghost"
                    size="icon"
                    className="size-6.5 text-muted-foreground hover:text-foreground"
                    onClick={() => {
                      copyValue("sim-url", endpointUrl);
                    }}
                  >
                    {copiedId === "sim-url" ? (
                      <Check className="size-3 text-emerald-500" />
                    ) : (
                      <Copy className="size-3" />
                    )}
                  </Button>
                ) : null}
              </div>
            </div>

            <div className="space-y-1.5">
              <div className="flex flex-wrap items-center justify-between gap-2">
                <Label htmlFor="sim-body" className="text-xs font-medium text-muted-foreground">
                  {t("catalogExtras.simulator.requestBody")}
                </Label>
                <div className="flex items-center gap-1">
                  <Button
                    type="button"
                    variant="ghost"
                    size="sm"
                    className="h-7 gap-1 px-2 text-[11px] text-muted-foreground hover:text-foreground"
                    onClick={formatBodyJson}
                  >
                    <Braces className="size-3" />
                    <span>JSON</span>
                  </Button>
                  <Button
                    type="button"
                    variant="ghost"
                    size="sm"
                    className="h-7 gap-1 px-2 text-[11px] text-muted-foreground hover:text-foreground"
                    disabled={!selectedCallModel}
                    onClick={() => {
                      applySample(selectedCallModel);
                    }}
                  >
                    <RotateCcw className="size-3" />
                    <span>{t("common.reset")}</span>
                  </Button>
                </div>
              </div>
              <Textarea
                id="sim-body"
                value={bodyText}
                onChange={(e) => {
                  setBodyText(e.target.value);
                  if (jsonError) setJsonError("");
                }}
                onKeyDown={(e) => {
                  if ((e.ctrlKey || e.metaKey) && e.key === "Enter" && !running && projectId && callModelId) {
                    e.preventDefault();
                    void runSimulation();
                  }
                }}
                rows={7}
                className={cn(
                  "mono rounded-lg bg-background/85 text-xs leading-relaxed",
                  jsonError && "border-destructive focus-visible:ring-destructive/30",
                )}
              />
              {jsonError ? <p className="text-[11px] text-destructive">{jsonError}</p> : null}
            </div>
          </section>

          {/* Simulation Output */}
          {!result ? (
            <div className="flex flex-col items-center justify-center gap-2 rounded-xl border border-dashed border-border/80 bg-muted/15 px-6 py-10 text-center">
              <FlaskConical className="size-6 text-muted-foreground/60" />
              <p className="text-xs font-medium text-muted-foreground">
                {t("catalogExtras.simulator.desc")}
              </p>
            </div>
          ) : (
            <div className="space-y-4">
              {/* Outcome Banner */}
              <div
                className={cn(
                  "flex items-start gap-2.5 rounded-xl border p-3.5",
                  result.ok
                    ? "border-emerald-500/35 bg-emerald-500/10 text-emerald-800 dark:text-emerald-200"
                    : "border-destructive/40 bg-destructive/10 text-destructive",
                )}
              >
                {result.ok ? (
                  <CheckCircle2 className="mt-0.5 size-4 shrink-0" />
                ) : (
                  <XCircle className="mt-0.5 size-4 shrink-0" />
                )}
                <div className="min-w-0 flex-1 space-y-1">
                  <div className="flex flex-wrap items-center gap-2 text-xs font-semibold">
                    <span>
                      {result.ok
                        ? result.selectedRule
                          ? t("catalogExtras.simulator.matchedRule", {
                              name: result.selectedRule.name || result.selectedRule.id,
                            })
                          : t("catalogExtras.simulator.localResponse")
                        : t("catalogExtras.simulator.noMatch", {
                            status: result.statusCode ?? 404,
                          })}
                    </span>
                    {result.selectedRule?.reason ? (
                      <Badge variant="outline" className="mono h-5 px-1.5 text-[10px]">
                        {result.selectedRule.reason}
                      </Badge>
                    ) : null}
                  </div>
                  {result.error ? <p className="text-xs">{result.error}</p> : null}
                  {result.validationWarning ? (
                    <p className="flex items-center gap-1 text-xs text-amber-600 dark:text-amber-400">
                      <AlertTriangle className="size-3.5 shrink-0" />
                      <span>{result.validationWarning}</span>
                    </p>
                  ) : null}
                </div>
              </div>

              {/* Candidate Pool Isolation Stats */}
              {result.candidateStats ? (
                <div className="grid grid-cols-2 gap-2.5 sm:grid-cols-4">
                  <div className="rounded-xl border border-border/80 bg-card/55 px-3 py-2.5">
                    <div className="text-[11px] text-muted-foreground">
                      {t("catalogExtras.simulator.statMatching")}
                    </div>
                    <div className="mono mt-0.5 text-lg font-semibold tabular-nums text-foreground">
                      {result.candidateStats.matchingType}
                    </div>
                  </div>
                  <div className="rounded-xl border border-border/80 bg-card/55 px-3 py-2.5">
                    <div className="text-[11px] text-muted-foreground">
                      {t("catalogExtras.simulator.statIsolated")}
                    </div>
                    <div className="mono mt-0.5 text-lg font-semibold tabular-nums text-muted-foreground">
                      {result.candidateStats.excludedByType}
                    </div>
                  </div>
                  <div className="rounded-xl border border-border/80 bg-card/55 px-3 py-2.5">
                    <div className="text-[11px] text-muted-foreground">
                      {t("catalogExtras.simulator.statSuspended")}
                    </div>
                    <div className="mono mt-0.5 text-lg font-semibold tabular-nums text-amber-600 dark:text-amber-400">
                      {result.candidateStats.excludedSuspended}
                    </div>
                  </div>
                  <div className="rounded-xl border border-border/80 bg-card/55 px-3 py-2.5">
                    <div className="text-[11px] text-muted-foreground">
                      {t("catalogExtras.simulator.statRulesChecked")}
                    </div>
                    <div className="mono mt-0.5 text-lg font-semibold tabular-nums text-foreground">
                      {result.trace.length}
                    </div>
                  </div>
                </div>
              ) : null}

              {/* Rule Execution Trace Timeline */}
              {result.trace.length > 0 ? (
                <section className="space-y-2.5">
                  <div className="flex items-center justify-between">
                    <h3 className="text-xs font-semibold text-foreground">
                      {t("catalogExtras.simulator.traceTitle")}
                    </h3>
                    <Badge variant="secondary" className="mono h-5 px-1.5 text-[10px]">
                      {result.trace.length}
                    </Badge>
                  </div>
                  <div className="rounded-xl border border-border/80 bg-card/45 p-3.5">
                    {result.trace.map((step, idx) => {
                      const isSelected = step.outcome === "selected";
                      const isRejected = step.outcome === "rejected";
                      const isLast = idx === result.trace.length - 1;
                      return (
                        <div key={`${step.ruleId}:${idx}`} className="relative flex gap-3">
                          <div className="flex flex-col items-center">
                            <span
                              className={cn(
                                "flex size-6 shrink-0 items-center justify-center rounded-full border",
                                isSelected
                                  ? "border-emerald-500/40 bg-emerald-500/15 text-emerald-600 dark:text-emerald-400"
                                  : isRejected
                                    ? "border-destructive/40 bg-destructive/15 text-destructive"
                                    : "border-border bg-muted/50 text-muted-foreground",
                              )}
                            >
                              {isSelected ? (
                                <CheckCircle2 className="size-3.5" />
                              ) : isRejected ? (
                                <XCircle className="size-3.5" />
                              ) : (
                                <SkipForward className="size-3.5" />
                              )}
                            </span>
                            {!isLast ? <span aria-hidden="true" className="my-1 w-px flex-1 bg-border/80" /> : null}
                          </div>
                          <div className={cn("min-w-0 flex-1", !isLast && "pb-3.5")}>
                            <div className="flex flex-wrap items-center justify-between gap-2">
                              <div className="flex min-w-0 items-center gap-2">
                                <span className="mono text-[10px] text-muted-foreground">#{idx + 1}</span>
                                <span className="truncate text-xs font-medium text-foreground">
                                  {step.name || step.slug}
                                </span>
                                <ModelTypeBadge type={step.modelType} compact />
                              </div>
                              <Badge
                                variant={isSelected ? "default" : isRejected ? "destructive" : "secondary"}
                                className="px-1.5 py-0 text-[10px]"
                              >
                                {t(`catalogExtras.simulator.outcomes.${step.outcome}` as never, {
                                  defaultValue: step.outcome,
                                })}
                              </Badge>
                            </div>
                            {step.detail ? (
                              <p className="mt-1 text-[11px] leading-relaxed text-muted-foreground">
                                {step.detail}
                              </p>
                            ) : null}
                          </div>
                        </div>
                      );
                    })}
                  </div>
                </section>
              ) : null}

              {/* Attempt Previews */}
              {result.attemptPreviews.length > 0 ? (
                <section className="space-y-2.5">
                  <div className="flex items-center justify-between">
                    <h3 className="text-xs font-semibold text-foreground">
                      {t("catalogExtras.simulator.previewsTitle")}
                    </h3>
                    <Badge variant="secondary" className="mono h-5 px-1.5 text-[10px]">
                      {result.attemptPreviews.length}
                    </Badge>
                  </div>
                  <div className="space-y-2.5">
                    {result.attemptPreviews.map((prev, idx) => {
                      const key = `${prev.providerId}:${prev.modelId}:${idx}`;
                      return (
                        <AttemptPreviewCard
                          key={key}
                          preview={prev}
                          index={idx}
                          copiedUrl={copiedId === `prev:${key}`}
                          onCopyUrl={() => {
                            if (prev.url) copyValue(`prev:${key}`, prev.url);
                          }}
                        />
                      );
                    })}
                  </div>
                </section>
              ) : null}
            </div>
          )}
        </div>

        {/* Sticky Action Footer */}
        <div className="flex items-center justify-between gap-2 border-t border-border/75 bg-muted/15 px-5 py-3">
          <Button
            type="button"
            variant="outline"
            size="sm"
            onClick={() => {
              onOpenChange(false);
            }}
          >
            {t("common.close")}
          </Button>
          <Button
            type="button"
            size="sm"
            className="gap-1.5 px-4"
            disabled={running || !projectId || !callModelId}
            onClick={() => {
              void runSimulation();
            }}
          >
            {running ? <Loader2 className="size-3.5 animate-spin" /> : <Play className="size-3.5" />}
            <span>
              {running ? t("catalogExtras.simulator.running") : t("catalogExtras.simulator.run")}
            </span>
          </Button>
        </div>
      </SheetContent>
    </Sheet>
  );
}
