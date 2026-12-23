import { useEffect, useMemo, useState } from "react";
import { useTranslation } from "react-i18next";
import {
  AlertTriangle,
  CheckCircle2,
  FlaskConical,
  Loader2,
  Play,
  SkipForward,
  XCircle,
} from "lucide-react";
import { toast } from "sonner";
import { useAuth } from "@/context/auth-provider";
import { cn } from "@/lib/utils";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { Label } from "@/components/ui/label";
import { Textarea } from "@/components/ui/textarea";
import { catalogErrorMessage, listCatalog, simulateRoute } from "../api";
import { buildProjectEndpointPath, MODEL_TYPE_META, normalizeModelType } from "../model-types";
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

export function RouteSimulatorDialog({
  open,
  onOpenChange,
  defaultModelType,
}: RouteSimulatorDialogProps) {
  const { t } = useTranslation();
  const { csrfToken } = useAuth();
  const [projects, setProjects] = useState<ParentItem[]>([]);
  const [callModels, setCallModels] = useState<ProjectModel[]>([]);
  const [projectId, setProjectId] = useState("");
  const [callModelId, setCallModelId] = useState("");
  const [bodyText, setBodyText] = useState("");
  const [running, setRunning] = useState(false);
  const [result, setResult] = useState<RouteSimulationResult | null>(null);

  useEffect(() => {
    if (!open) return;
    const controller = new AbortController();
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
          }
        }
      })
      .catch(() => {});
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

  function selectProject(nextProjectId: string) {
    setProjectId(nextProjectId);
    setResult(null);
    const matching = callModels.filter((cm) => cm.projectId === nextProjectId);
    const preferred =
      (defaultModelType ? matching.find((c) => c.modelType === defaultModelType) : null) ??
      matching[0] ??
      null;
    if (preferred) {
      setCallModelId(preferred.id);
      const mt = normalizeModelType(preferred.modelType);
      setBodyText(JSON.stringify(MODEL_TYPE_META[mt].sampleBody(preferred.slug), null, 2));
    } else {
      setCallModelId("");
      setBodyText("{}");
    }
  }

  function selectCallModel(nextCmId: string) {
    setCallModelId(nextCmId);
    setResult(null);
    const cm = projectCallModels.find((c) => c.id === nextCmId);
    if (cm) {
      const mt = normalizeModelType(cm.modelType);
      setBodyText(JSON.stringify(MODEL_TYPE_META[mt].sampleBody(cm.slug), null, 2));
    }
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
    } catch {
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

  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent className="flex max-h-[88vh] w-[94vw] max-w-4xl flex-col gap-0 overflow-hidden p-0">
        <DialogHeader className="border-b border-border/80 px-5 py-4 text-start">
          <div className="flex items-center gap-2.5">
            <div className="flex size-9 items-center justify-center rounded-xl border border-primary/30 bg-primary/10 text-primary">
              <FlaskConical className="size-4.5" />
            </div>
            <div>
              <DialogTitle className="text-base font-semibold">
                {t("catalogExtras.simulator.title")}
              </DialogTitle>
              <DialogDescription className="text-xs">
                {t("catalogExtras.simulator.desc")}
              </DialogDescription>
            </div>
          </div>
        </DialogHeader>

        <div className="min-h-0 flex-1 space-y-4 overflow-y-auto px-5 py-4">
          {/* Input Controls */}
          <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
            <div className="space-y-1.5">
              <Label className="text-xs font-medium text-muted-foreground">
                {t("catalogExtras.simulator.project")}
              </Label>
              <select
                value={projectId}
                onChange={(e) => {
                  selectProject(e.target.value);
                }}
                className="h-9 w-full rounded-lg border border-input bg-background px-2.5 text-xs text-foreground"
              >
                <option value="">{t("catalogExtras.simulator.selectProject")}</option>
                {projects.map((p) => (
                  <option key={p.id} value={p.id}>
                    {p.name || p.slug} ({p.slug})
                  </option>
                ))}
              </select>
            </div>

            <div className="space-y-1.5">
              <Label className="text-xs font-medium text-muted-foreground">
                {t("catalogExtras.simulator.callModel")}
              </Label>
              <select
                value={callModelId}
                onChange={(e) => {
                  selectCallModel(e.target.value);
                }}
                className="h-9 w-full rounded-lg border border-input bg-background px-2.5 text-xs text-foreground"
              >
                <option value="">{t("catalogExtras.simulator.selectCallModel")}</option>
                {projectCallModels.map((cm) => (
                  <option key={cm.id} value={cm.id}>
                    [{cm.modelType.toUpperCase()}] {cm.name || cm.slug} ({cm.slug})
                  </option>
                ))}
              </select>
            </div>
          </div>

          <div className="flex flex-wrap items-center justify-between gap-2 rounded-lg border border-border/75 bg-muted/30 px-3 py-2">
            <div className="flex items-center gap-2">
              <Badge variant="outline" className="mono text-[10px] font-semibold">
                POST
              </Badge>
              <code className="mono text-xs text-foreground">{endpointPath}</code>
            </div>
            {selectedCallModel ? <ModelTypeBadge type={selectedCallModel.modelType} /> : null}
          </div>

          <div className="space-y-1.5">
            <div className="flex items-center justify-between">
              <Label className="text-xs font-medium text-muted-foreground">
                {t("catalogExtras.simulator.requestBody")}
              </Label>
              <Button
                type="button"
                size="sm"
                className="h-7.5 gap-1.5 px-3 text-xs"
                disabled={running || !projectId || !callModelId}
                onClick={() => {
                  void runSimulation();
                }}
              >
                {running ? <Loader2 className="size-3.5 animate-spin" /> : <Play className="size-3.5" />}
                <span>{running ? t("catalogExtras.simulator.running") : t("catalogExtras.simulator.run")}</span>
              </Button>
            </div>
            <Textarea
              value={bodyText}
              onChange={(e) => {
                setBodyText(e.target.value);
              }}
              rows={5}
              className="mono text-xs"
            />
          </div>

          {/* Simulation Result */}
          {result ? (
            <div className="space-y-4 border-t border-border/80 pt-4">
              {/* Outcome Banner */}
              <div
                className={cn(
                  "flex items-start gap-2.5 rounded-xl border p-3.5",
                  result.ok
                    ? "border-emerald-500/30 bg-emerald-500/10 text-emerald-800 dark:text-emerald-200"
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
                      <Badge variant="outline" className="mono text-[10px]">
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
                <div className="grid grid-cols-2 gap-2 sm:grid-cols-4">
                  <div className="rounded-lg border border-border/75 bg-card/50 px-3 py-2">
                    <div className="text-[11px] text-muted-foreground">
                      {t("catalogExtras.simulator.statMatching")}
                    </div>
                    <div className="mono text-base font-semibold text-foreground">
                      {result.candidateStats.matchingType}
                    </div>
                  </div>
                  <div className="rounded-lg border border-border/75 bg-card/50 px-3 py-2">
                    <div className="text-[11px] text-muted-foreground">
                      {t("catalogExtras.simulator.statIsolated")}
                    </div>
                    <div className="mono text-base font-semibold text-muted-foreground">
                      {result.candidateStats.excludedByType}
                    </div>
                  </div>
                  <div className="rounded-lg border border-border/75 bg-card/50 px-3 py-2">
                    <div className="text-[11px] text-muted-foreground">
                      {t("catalogExtras.simulator.statSuspended")}
                    </div>
                    <div className="mono text-base font-semibold text-amber-600 dark:text-amber-400">
                      {result.candidateStats.excludedSuspended}
                    </div>
                  </div>
                  <div className="rounded-lg border border-border/75 bg-card/50 px-3 py-2">
                    <div className="text-[11px] text-muted-foreground">
                      {t("catalogExtras.simulator.statRulesChecked")}
                    </div>
                    <div className="mono text-base font-semibold text-foreground">
                      {result.trace.length}
                    </div>
                  </div>
                </div>
              ) : null}

              {/* Rule Execution Trace */}
              {result.trace.length > 0 ? (
                <div className="space-y-2">
                  <div className="text-xs font-semibold text-foreground">
                    {t("catalogExtras.simulator.traceTitle")}
                  </div>
                  <div className="space-y-1.5">
                    {result.trace.map((step, idx) => {
                      const isSelected = step.outcome === "selected";
                      const isRejected = step.outcome === "rejected";
                      return (
                        <div
                          key={`${step.ruleId}:${idx}`}
                          className={cn(
                            "flex flex-wrap items-center justify-between gap-2 rounded-lg border px-3 py-2 text-xs",
                            isSelected
                              ? "border-emerald-500/40 bg-emerald-500/5"
                              : isRejected
                                ? "border-destructive/40 bg-destructive/5"
                                : "border-border/70 bg-background/60",
                          )}
                        >
                          <div className="flex min-w-0 items-center gap-2">
                            <span className="mono text-[10px] text-muted-foreground">#{idx + 1}</span>
                            {isSelected ? (
                              <CheckCircle2 className="size-3.5 shrink-0 text-emerald-500" />
                            ) : isRejected ? (
                              <XCircle className="size-3.5 shrink-0 text-destructive" />
                            ) : (
                              <SkipForward className="size-3.5 shrink-0 text-muted-foreground" />
                            )}
                            <span className="truncate font-medium">{step.name || step.slug}</span>
                            <ModelTypeBadge type={step.modelType} compact />
                            <Badge variant="outline" className="mono px-1.5 py-0 text-[10px]">
                              {step.mode}
                            </Badge>
                          </div>
                          <div className="flex items-center gap-2 text-[11px] text-muted-foreground">
                            <span className="truncate">{step.detail}</span>
                            <Badge
                              variant={isSelected ? "default" : isRejected ? "destructive" : "secondary"}
                              className="px-1.5 py-0 text-[10px]"
                            >
                              {t(`catalogExtras.simulator.outcomes.${step.outcome}` as never, {
                                defaultValue: step.outcome,
                              })}
                            </Badge>
                          </div>
                        </div>
                      );
                    })}
                  </div>
                </div>
              ) : null}

              {/* Attempt Previews */}
              {result.attemptPreviews.length > 0 ? (
                <div className="space-y-2">
                  <div className="text-xs font-semibold text-foreground">
                    {t("catalogExtras.simulator.previewsTitle")}
                  </div>
                  <div className="space-y-2">
                    {result.attemptPreviews.map((prev, idx) => (
                      <div
                        key={`${prev.providerId}:${prev.modelId}:${idx}`}
                        className="space-y-2 rounded-xl border border-border/80 bg-card/50 p-3"
                      >
                        <div className="flex flex-wrap items-center justify-between gap-2">
                          <div className="flex items-center gap-2">
                            <Badge variant={prev.role === "primary" ? "default" : "secondary"} className="text-[10px]">
                              {prev.role === "primary"
                                ? t("catalogExtras.routeConfig.primary")
                                : t("catalogExtras.routeConfig.fallbackN", { index: idx })}
                            </Badge>
                            <span className="text-xs font-semibold">
                              {prev.providerName} / {prev.modelName}
                            </span>
                          </div>
                          <div className="flex items-center gap-1.5 text-[11px] text-muted-foreground">
                            {prev.maxAttempts ? (
                              <Badge variant="outline" className="mono text-[10px]">
                                maxAttempts: {prev.maxAttempts}
                              </Badge>
                            ) : null}
                            {prev.timeoutMs ? (
                              <Badge variant="outline" className="mono text-[10px]">
                                {prev.timeoutMs}ms
                              </Badge>
                            ) : null}
                          </div>
                        </div>

                        {prev.url ? (
                          <div className="flex items-center gap-2 rounded-md border border-border/60 bg-background/70 px-2.5 py-1.5">
                            <Badge variant="outline" className="mono text-[10px]">
                              POST
                            </Badge>
                            <code className="mono truncate text-[11px] text-foreground">{prev.url}</code>
                          </div>
                        ) : null}

                        {prev.error ? (
                          <p className="text-xs text-destructive">{prev.error}</p>
                        ) : prev.rejected ? (
                          <p className="text-xs text-destructive">
                            HTTP {prev.rejected.statusCode}: {prev.rejected.message}
                          </p>
                        ) : prev.body ? (
                          <pre className="mono max-h-40 overflow-auto rounded-md border border-border/60 bg-muted/40 p-2 text-[11px] leading-relaxed">
                            {JSON.stringify(prev.body, null, 2)}
                          </pre>
                        ) : null}
                      </div>
                    ))}
                  </div>
                </div>
              ) : null}
            </div>
          ) : null}
        </div>
      </DialogContent>
    </Dialog>
  );
}
