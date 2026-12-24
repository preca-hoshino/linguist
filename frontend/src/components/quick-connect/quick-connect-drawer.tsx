import { useEffect, useMemo, useState } from "react";
import { useTranslation } from "react-i18next";
import { Link } from "react-router";
import {
  ArrowUpRight,
  Bot,
  Check,
  Code2,
  Copy,
  Eye,
  EyeOff,
  MessageSquareText,
  Plug,
  Terminal,
  Zap,
} from "lucide-react";
import { toast } from "sonner";
import { cn } from "@/lib/utils";
import { getCatalogDetails, listCatalog } from "@/features/catalog/api";
import { ModelTypeBadge } from "@/features/catalog/components/model-type-tabs";
import { normalizeModelType } from "@/features/catalog/model-types";
import { catalogPath } from "@/features/catalog/navigation";
import type { ModelType, ParentItem, ProjectModel } from "@/features/catalog/types";
import type { McpEndpointListItem } from "@/features/mcp-gateway/mcp-editor-dialog";
import { LobeIcon } from "@/components/lobe-icon";
import {
  SearchableSelect,
  type SearchableSelectOption,
} from "@/components/searchable-select";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import {
  Sheet,
  SheetContent,
  SheetDescription,
  SheetHeader,
  SheetTitle,
} from "@/components/ui/sheet";
import {
  getMcpClientSnippets,
  getModelClientSnippets,
  type ClientSnippet,
} from "./client-snippets";
import type { QuickConnectDomain } from "./quick-connect-context";

function ClientIcon({ snippet, size = 16 }: { snippet: ClientSnippet; size?: number }) {
  if (snippet.iconKind === "lobe" && snippet.iconSlug) {
    return <LobeIcon slug={snippet.iconSlug} label={snippet.name} size={size} />;
  }
  if (snippet.iconKind === "terminal") {
    return <Terminal style={{ width: size, height: size }} className="shrink-0 text-muted-foreground" />;
  }
  if (snippet.iconKind === "chatbox") {
    return <MessageSquareText style={{ width: size, height: size }} className="shrink-0 text-sky-500" />;
  }
  return <Code2 style={{ width: size, height: size }} className="shrink-0 text-blue-500" />;
}

function TimelineStep({
  step,
  title,
  done,
  active,
  isLast = false,
  action,
  children,
}: {
  step: number;
  title: string;
  done: boolean;
  active: boolean;
  isLast?: boolean;
  action?: React.ReactNode;
  children: React.ReactNode;
}) {
  return (
    <div className="relative flex gap-3.5">
      <div className="flex flex-col items-center">
        <span
          className={cn(
            "flex size-6 shrink-0 items-center justify-center rounded-full border text-[11px] font-semibold transition-colors",
            done
              ? "border-emerald-500/40 bg-emerald-500/15 text-emerald-600 dark:text-emerald-400"
              : active
                ? "border-primary bg-primary text-primary-foreground shadow-xs"
                : "border-border bg-muted/40 text-muted-foreground",
          )}
        >
          {done ? <Check className="size-3.5" /> : step}
        </span>
        {!isLast ? (
          <span
            aria-hidden="true"
            className={cn(
              "mt-1.5 w-px flex-1",
              done ? "bg-emerald-500/35" : "bg-border/80",
            )}
          />
        ) : null}
      </div>

      <div className={cn("min-w-0 flex-1", !isLast && "pb-6")}>
        <div
          className={cn(
            "mb-2.5 flex items-center justify-between gap-2 text-sm font-semibold leading-6",
            !active && !done ? "text-muted-foreground" : "text-foreground",
          )}
        >
          <span>{title}</span>
          {action}
        </div>
        {children}
      </div>
    </div>
  );
}

function ClientIntegrationPanel({
  snippets,
  activeClientId,
  onSelectClient,
  onCopyText,
  copiedId,
  emptyHint,
}: {
  snippets: ClientSnippet[];
  activeClientId: string;
  onSelectClient: (id: string) => void;
  onCopyText: (id: string, text: string) => void;
  copiedId: string | null;
  emptyHint: string;
}) {
  const { t } = useTranslation();
  const active = snippets.find((s) => s.id === activeClientId) ?? snippets[0] ?? null;

  if (!active) {
    return (
      <div className="rounded-xl border border-dashed border-border/80 bg-muted/15 px-4 py-6 text-center text-xs text-muted-foreground">
        {emptyHint}
      </div>
    );
  }

  const clientOptions = snippets.map<SearchableSelectOption>((item) => ({
    value: item.id,
    label: item.name,
    sublabel: item.filename ?? item.language,
    icon: <ClientIcon snippet={item} size={16} />,
  }));

  return (
    <div className="space-y-3">
      <SearchableSelect
        ariaLabel={t("quickConnect.clientListAria")}
        value={active.id}
        options={clientOptions}
        onSelect={onSelectClient}
        placeholder={t("quickConnect.clientListAria")}
        searchPlaceholder={t("quickConnect.searchPlaceholder")}
        emptyText={emptyHint}
      />

      {/* Code Block or Plain-text Steps */}
      {active.mode === "code" ? (
        <div className="overflow-hidden rounded-xl border border-border/80 bg-zinc-950 text-zinc-100 shadow-xs dark:bg-zinc-900/90">
          <div className="flex items-center justify-between gap-2 border-b border-white/10 bg-white/[0.03] px-3 py-2">
            <div className="flex min-w-0 items-center gap-2">
              <ClientIcon snippet={active} size={14} />
              <span className="mono truncate text-[11px] font-medium text-zinc-300">
                {active.filename ?? active.language ?? active.name}
              </span>
            </div>
            <Button
              type="button"
              variant="ghost"
              size="sm"
              className="h-6.5 gap-1.5 px-2 text-[11px] text-zinc-300 hover:bg-white/10 hover:text-white"
              onClick={() => {
                onCopyText(`code:${active.id}`, active.code ?? "");
              }}
            >
              {copiedId === `code:${active.id}` ? (
                <Check className="size-3 text-emerald-400" />
              ) : (
                <Copy className="size-3" />
              )}
              <span>{copiedId === `code:${active.id}` ? t("common.copied") : t("common.copy")}</span>
            </Button>
          </div>
          <pre className="mono max-h-[320px] overflow-auto p-3.5 text-[11.5px] leading-relaxed whitespace-pre">
            {active.code}
          </pre>
        </div>
      ) : (
        <div className="space-y-3 rounded-xl border border-border/80 bg-card/55 p-3.5">
          {active.steps && active.steps.length > 0 ? (
            <ol className="space-y-2 border-t border-border/60 pt-3 text-xs leading-relaxed text-foreground/90">
              {active.steps.map((line, idx) => (
                <li key={idx} className="flex items-start gap-2.5">
                  <span className="mono mt-0.5 flex size-4.5 shrink-0 items-center justify-center rounded-full bg-muted text-[10px] font-semibold text-muted-foreground">
                    {idx + 1}
                  </span>
                  <span className="min-w-0 flex-1">{line}</span>
                </li>
              ))}
            </ol>
          ) : null}
        </div>
      )}
    </div>
  );
}

function maskSecret(secret: string): string {
  const trimmed = secret.trim();
  if (!trimmed) return "";
  if (trimmed.length <= 10) return "••••••••";
  return `${trimmed.slice(0, 6)}••••••${trimmed.slice(-4)}`;
}

function KeyVisibilityButton({
  value,
  revealed,
  onToggle,
}: {
  value: string;
  revealed: boolean;
  onToggle: () => void;
}) {
  const { t } = useTranslation();
  const hasKey = Boolean(value.trim());
  const displayValue = hasKey
    ? revealed
      ? value
      : maskSecret(value)
    : t("quickConnect.noKeyHint");
  const label = revealed ? t("quickConnect.hideKey") : t("quickConnect.showKey");

  return (
    <Button
      type="button"
      variant="outline"
      size="sm"
      className="h-9 max-w-[240px] shrink-0 gap-1.5 px-2.5 text-xs"
      aria-label={label}
      aria-pressed={revealed}
      title={label}
      disabled={!hasKey}
      onClick={onToggle}
    >
      {revealed ? <EyeOff className="size-3.5 shrink-0" /> : <Eye className="size-3.5 shrink-0" />}
      <span className="mono max-w-[180px] truncate">{displayValue}</span>
    </Button>
  );
}

interface QuickConnectDrawerProps {
  open: boolean;
  domain: QuickConnectDomain;
  onOpenChange: (open: boolean) => void;
  onDomainChange: (domain: QuickConnectDomain) => void;
}

export function QuickConnectDrawer({
  open,
  domain,
  onOpenChange,
  onDomainChange,
}: QuickConnectDrawerProps) {
  const { t } = useTranslation();
  const [copiedId, setCopiedId] = useState<string | null>(null);
  const [revealKey, setRevealKey] = useState(false);

  // Model state
  const [projects, setProjects] = useState<ParentItem[]>([]);
  const [projectModels, setProjectModels] = useState<ProjectModel[]>([]);
  const [loadingProjects, setLoadingProjects] = useState(false);
  const [loadingModels, setLoadingModels] = useState(false);
  const [projectId, setProjectId] = useState("");
  const [projectApiKey, setProjectApiKey] = useState("");
  const [callModelId, setCallModelId] = useState("");
  const [modelClientId, setModelClientId] = useState("curl");

  // MCP state
  const [mcpEndpoints, setMcpEndpoints] = useState<McpEndpointListItem[]>([]);
  const [loadingMcp, setLoadingMcp] = useState(false);
  const [mcpEndpointId, setMcpEndpointId] = useState("");
  const [mcpApiKey, setMcpApiKey] = useState("");
  const [mcpAllowQueryToken, setMcpAllowQueryToken] = useState(false);
  const [mcpAuthMode, setMcpAuthMode] = useState<"bearer" | "query">("bearer");
  const [mcpClientId, setMcpClientId] = useState("curl");

  useEffect(() => {
    setRevealKey(false);
  }, [open, domain, projectId, mcpEndpointId]);

  const copyText = (id: string, text: string) => {
    void navigator.clipboard.writeText(text);
    setCopiedId(id);
    toast.success(t("common.copied"));
    window.setTimeout(() => {
      setCopiedId((cur) => (cur === id ? null : cur));
    }, 1500);
  };

  // Load projects when drawer opens on model tab
  useEffect(() => {
    if (!open || domain !== "model") return;
    const controller = new AbortController();
    setLoadingProjects(true);
    void listCatalog("projects", "page_size=100", controller.signal)
      .then((res) => {
        if (controller.signal.aborted) return;
        setProjects(res.items);
        setProjectId((prev) =>
          prev && res.items.some((p) => p.id === prev) ? prev : (res.items[0]?.id ?? ""),
        );
      })
      .catch(() => {})
      .finally(() => {
        if (!controller.signal.aborted) setLoadingProjects(false);
      });
    return () => {
      controller.abort();
    };
  }, [open, domain]);

  // Load selected project API key & project models
  useEffect(() => {
    if (!open || domain !== "model" || !projectId) {
      setProjectModels([]);
      setProjectApiKey("");
      return;
    }
    const controller = new AbortController();
    setProjectApiKey("");
    setProjectModels([]);
    setCallModelId("");
    setLoadingModels(true);
    void Promise.all([
      getCatalogDetails("projects", `id=${encodeURIComponent(projectId)}`, controller.signal).catch(() => null),
      listCatalog(
        "project-models",
        `project_id=${encodeURIComponent(projectId)}&page_size=100`,
        controller.signal,
      ),
    ])
      .then(([detail, modelsRes]) => {
        if (controller.signal.aborted) return;
        setProjectApiKey(detail?.item.apiKey ?? "");
        setProjectModels(modelsRes.items);
        setCallModelId((prev) =>
          prev && modelsRes.items.some((m) => m.id === prev)
            ? prev
            : (modelsRes.items.find((m) => m.enabled)?.id ?? modelsRes.items[0]?.id ?? ""),
        );
      })
      .catch(() => {})
      .finally(() => {
        if (!controller.signal.aborted) setLoadingModels(false);
      });
    return () => {
      controller.abort();
    };
  }, [open, domain, projectId]);

  // Load MCP endpoints when drawer opens on MCP tab
  useEffect(() => {
    if (!open || domain !== "mcp") return;
    const controller = new AbortController();
    setLoadingMcp(true);
    fetch("/api/v1/mcp/endpoints?page=1&pageSize=100", {
      credentials: "same-origin",
      signal: controller.signal,
    })
      .then((r) => (r.ok ? r.json() : null))
      .then((d: { items?: McpEndpointListItem[] } | null) => {
        if (controller.signal.aborted || !d?.items) return;
        const list = d.items;
        setMcpEndpoints(list);
        setMcpEndpointId((prev) =>
          prev && list.some((e) => e.id === prev)
            ? prev
            : (list.find((e) => !e.isSystem && e.enabled)?.id ?? list[0]?.id ?? ""),
        );
      })
      .catch(() => {})
      .finally(() => {
        if (!controller.signal.aborted) setLoadingMcp(false);
      });
    return () => {
      controller.abort();
    };
  }, [open, domain]);

  // Load selected MCP endpoint detail for API Key & query token flag
  useEffect(() => {
    if (!open || domain !== "mcp" || !mcpEndpointId) {
      setMcpApiKey("");
      setMcpAllowQueryToken(false);
      return;
    }
    const controller = new AbortController();
    setMcpApiKey("");
    setMcpAllowQueryToken(false);
    setMcpAuthMode("bearer");
    fetch(`/api/v1/mcp/endpoints/detail?id=${encodeURIComponent(mcpEndpointId)}`, {
      credentials: "same-origin",
      signal: controller.signal,
    })
      .then((r) => (r.ok ? r.json() : null))
      .then((d: { item?: { apiKey?: string; allowQueryToken?: boolean } } | null) => {
        if (controller.signal.aborted || !d?.item) return;
        setMcpApiKey(d.item.apiKey ?? "");
        const allowQuery = Boolean(d.item.allowQueryToken);
        setMcpAllowQueryToken(allowQuery);
        if (!allowQuery) setMcpAuthMode("bearer");
      })
      .catch(() => {});
    return () => {
      controller.abort();
    };
  }, [open, domain, mcpEndpointId]);

  const selectedProject = useMemo(
    () => projects.find((p) => p.id === projectId) ?? null,
    [projects, projectId],
  );
  const selectedCallModel = useMemo(
    () => projectModels.find((m) => m.id === callModelId) ?? null,
    [projectModels, callModelId],
  );
  const selectedMcpEndpoint = useMemo(
    () => mcpEndpoints.find((e) => e.id === mcpEndpointId) ?? null,
    [mcpEndpoints, mcpEndpointId],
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
      projectModels.map((m) => ({
        value: m.id,
        label: m.name || m.slug,
        sublabel: m.slug,
        searchText: m.modelType,
        icon: <LobeIcon slug={m.icon} label={m.name || m.slug} size={18} />,
        badge: <ModelTypeBadge type={m.modelType} compact />,
      })),
    [projectModels],
  );

  const mcpOptions = useMemo<SearchableSelectOption[]>(
    () =>
      mcpEndpoints.map((ep) => ({
        value: ep.id,
        label: ep.name || ep.slug,
        icon: <LobeIcon slug={ep.icon || (ep.isSystem ? "system" : "mcp")} label={ep.name || ep.slug} size={18} />,
        badge: ep.isSystem ? (
          <Badge variant="secondary" className="px-1.5 py-0 text-[10px]">
            {t("logs.system")}
          </Badge>
        ) : !ep.enabled ? (
          <Badge variant="outline" className="px-1.5 py-0 text-[10px] text-muted-foreground">
            {t("common.disabled")}
          </Badge>
        ) : undefined,
      })),
    [mcpEndpoints, t],
  );

  const effectiveModelType: ModelType = normalizeModelType(selectedCallModel?.modelType);
  const displayedProjectKey = projectApiKey
    ? revealKey
      ? projectApiKey
      : "YOUR_PROJECT_API_KEY"
    : "YOUR_PROJECT_API_KEY";
  const displayedMcpKey = mcpApiKey
    ? revealKey
      ? mcpApiKey
      : "YOUR_MCP_API_KEY"
    : "YOUR_MCP_API_KEY";

  const modelSnippets = useMemo(
    () =>
      selectedProject && selectedCallModel
        ? getModelClientSnippets({
            projectSlug: selectedProject.slug,
            modelSlug: selectedCallModel.slug,
            modelType: effectiveModelType,
            apiKey: displayedProjectKey,
            t,
          })
        : [],
    [selectedProject, selectedCallModel, effectiveModelType, displayedProjectKey, t],
  );

  const mcpSnippets = useMemo(
    () =>
      selectedMcpEndpoint
        ? getMcpClientSnippets({
            endpointSlug: selectedMcpEndpoint.slug,
            apiKey: displayedMcpKey,
            authMode: mcpAuthMode,
            t,
          })
        : [],
    [selectedMcpEndpoint, displayedMcpKey, mcpAuthMode, t],
  );

  return (
    <Sheet open={open} onOpenChange={onOpenChange}>
      <SheetContent
        side="right"
        className="flex h-full w-full flex-col gap-0 p-0 sm:max-w-xl md:max-w-[640px]"
      >
        <SheetHeader className="border-b border-border/75 px-5 py-4 text-start">
          <div className="flex items-center gap-3 pe-8">
            <div className="flex size-9 shrink-0 items-center justify-center rounded-xl border border-primary/25 bg-primary/10 text-primary">
              <Zap className="size-4.5" />
            </div>
            <div className="min-w-0 flex-1">
              <SheetTitle className="text-base font-semibold tracking-tight">
                {t("quickConnect.title")}
              </SheetTitle>
              <SheetDescription className="text-xs">
                {t("quickConnect.subtitle")}
              </SheetDescription>
            </div>
          </div>

          {/* Top Domain Switcher: Model | MCP */}
          <div
            role="tablist"
            aria-label={t("quickConnect.domainAria")}
            className="mt-3 grid grid-cols-2 gap-1 rounded-lg border border-border/80 bg-muted/40 p-1"
          >
            <button
              type="button"
              role="tab"
              aria-selected={domain === "model"}
              onClick={() => {
                onDomainChange("model");
              }}
              className={cn(
                "inline-flex h-8 items-center justify-center gap-1.5 rounded-md text-xs font-medium transition-all",
                domain === "model"
                  ? "bg-background text-foreground shadow-xs ring-1 ring-border/70"
                  : "text-muted-foreground hover:text-foreground",
              )}
            >
              <Bot className="size-3.5" />
              <span>{t("quickConnect.tabs.model")}</span>
            </button>
            <button
              type="button"
              role="tab"
              aria-selected={domain === "mcp"}
              onClick={() => {
                onDomainChange("mcp");
              }}
              className={cn(
                "inline-flex h-8 items-center justify-center gap-1.5 rounded-md text-xs font-medium transition-all",
                domain === "mcp"
                  ? "bg-background text-foreground shadow-xs ring-1 ring-border/70"
                  : "text-muted-foreground hover:text-foreground",
              )}
            >
              <Plug className="size-3.5" />
              <span>{t("quickConnect.tabs.mcp")}</span>
            </button>
          </div>
        </SheetHeader>

        {/* Main Stepped Scroll Body */}
        <div className="min-h-0 flex-1 overflow-y-auto px-5 py-5">
          {domain === "model" ? (
            <div>
              <TimelineStep
                step={1}
                title={t("quickConnect.model.step1Title")}
                done={Boolean(selectedProject)}
                active={!selectedProject}
                action={
                  <Button asChild type="button" variant="ghost" size="sm" className="h-7 gap-1 px-2 text-xs">
                    <Link
                      to={selectedProject ? catalogPath("projects", { edit: selectedProject.id }) : catalogPath("projects")}
                      onClick={() => {
                        onOpenChange(false);
                      }}
                    >
                      <span>{t("quickConnect.jump")}</span>
                      <ArrowUpRight className="size-3.5" />
                    </Link>
                  </Button>
                }
              >
                <div className="space-y-2.5">
                  <div className="flex items-center gap-2">
                    <SearchableSelect
                      className="flex-1"
                      ariaLabel={t("quickConnect.model.step1Title")}
                      value={projectId}
                      options={projectOptions}
                      onSelect={(nextId) => {
                        setProjectId(nextId);
                        setCallModelId("");
                      }}
                      placeholder={t("quickConnect.model.selectProject")}
                      searchPlaceholder={t("quickConnect.searchPlaceholder")}
                      emptyText={t("quickConnect.emptyOptions")}
                      loading={loadingProjects}
                    />
                    <KeyVisibilityButton
                      value={projectApiKey}
                      revealed={revealKey}
                      onToggle={() => {
                        setRevealKey((v) => !v);
                      }}
                    />
                  </div>
                </div>
              </TimelineStep>

              <TimelineStep
                step={2}
                title={t("quickConnect.model.step2Title")}
                done={Boolean(selectedCallModel)}
                active={Boolean(selectedProject) && !selectedCallModel}
                action={
                  selectedCallModel ? (
                    <Button asChild type="button" variant="ghost" size="sm" className="h-7 gap-1 px-2 text-xs">
                      <Link
                        to={catalogPath("project-models", { edit: selectedCallModel.id })}
                        onClick={() => {
                          onOpenChange(false);
                        }}
                      >
                        <span>{t("quickConnect.jump")}</span>
                        <ArrowUpRight className="size-3.5" />
                      </Link>
                    </Button>
                  ) : null
                }
              >
                <div className="space-y-2.5">
                  <SearchableSelect
                    ariaLabel={t("quickConnect.model.step2Title")}
                    value={callModelId}
                    options={modelOptions}
                    onSelect={setCallModelId}
                    placeholder={t("quickConnect.model.selectModel")}
                    searchPlaceholder={t("quickConnect.searchPlaceholder")}
                    emptyText={t("quickConnect.model.noModels")}
                    loading={loadingModels}
                    disabled={!selectedProject}
                  />

                </div>
              </TimelineStep>

              <TimelineStep
                step={3}
                title={t("quickConnect.model.step3Title")}
                done={false}
                active={Boolean(selectedProject && selectedCallModel)}
                isLast
              >
                <ClientIntegrationPanel
                  snippets={modelSnippets}
                  activeClientId={modelClientId}
                  onSelectClient={setModelClientId}
                  copiedId={copiedId}
                  onCopyText={copyText}
                  emptyHint={t("quickConnect.model.completeStepsHint")}
                />
              </TimelineStep>
            </div>
          ) : (
            <div>
              <TimelineStep
                step={1}
                title={t("quickConnect.mcp.step1Title")}
                done={Boolean(selectedMcpEndpoint)}
                active={!selectedMcpEndpoint}
                action={
                  <Button asChild type="button" variant="ghost" size="sm" className="h-7 gap-1 px-2 text-xs">
                    <Link
                      to={
                        selectedMcpEndpoint
                          ? `/mcp-endpoints?edit=${encodeURIComponent(selectedMcpEndpoint.id)}`
                          : "/mcp-endpoints"
                      }
                      onClick={() => {
                        onOpenChange(false);
                      }}
                    >
                      <span>{t("quickConnect.jump")}</span>
                      <ArrowUpRight className="size-3.5" />
                    </Link>
                  </Button>
                }
              >
                <div className="flex items-center gap-2">
                  <SearchableSelect
                    className="flex-1"
                    ariaLabel={t("quickConnect.mcp.step1Title")}
                    value={mcpEndpointId}
                    options={mcpOptions}
                    onSelect={setMcpEndpointId}
                    placeholder={t("quickConnect.mcp.selectEndpoint")}
                    searchPlaceholder={t("quickConnect.searchPlaceholder")}
                    emptyText={t("quickConnect.mcp.noEndpoints")}
                    loading={loadingMcp}
                  />
                  <KeyVisibilityButton
                    value={mcpApiKey}
                    revealed={revealKey}
                    onToggle={() => {
                      setRevealKey((v) => !v);
                    }}
                  />
                </div>
              </TimelineStep>

              <TimelineStep
                step={2}
                title={t("quickConnect.mcp.step2Title")}
                done={Boolean(selectedMcpEndpoint)}
                active={Boolean(selectedMcpEndpoint)}
              >
                {selectedMcpEndpoint ? (
                  mcpAllowQueryToken ? (
                    <SearchableSelect
                      ariaLabel={t("quickConnect.mcp.step2Title")}
                      value={mcpAuthMode}
                      options={[
                        {
                          value: "bearer",
                          label: t("quickConnect.mcp.authModeBearer"),
                        },
                        {
                          value: "query",
                          label: t("quickConnect.mcp.authModeQuery"),
                        },
                      ]}
                      onSelect={(value) => {
                        setMcpAuthMode(value as "bearer" | "query");
                      }}
                      placeholder={t("quickConnect.mcp.step2Title")}
                      searchPlaceholder={t("quickConnect.searchPlaceholder")}
                      emptyText={t("quickConnect.emptyOptions")}
                    />
                  ) : null
                ) : (
                  <div className="rounded-xl border border-dashed border-border/80 bg-muted/15 px-4 py-4 text-xs text-muted-foreground">
                    {t("quickConnect.mcp.selectEndpointHint")}
                  </div>
                )}
              </TimelineStep>

              <TimelineStep
                step={3}
                title={t("quickConnect.mcp.step3Title")}
                done={false}
                active={Boolean(selectedMcpEndpoint)}
                isLast
              >
                <ClientIntegrationPanel
                  snippets={mcpSnippets}
                  activeClientId={mcpClientId}
                  onSelectClient={setMcpClientId}
                  copiedId={copiedId}
                  onCopyText={copyText}
                  emptyHint={t("quickConnect.mcp.selectEndpointHint")}
                />
              </TimelineStep>
            </div>
          )}
        </div>


      </SheetContent>
    </Sheet>
  );
}
