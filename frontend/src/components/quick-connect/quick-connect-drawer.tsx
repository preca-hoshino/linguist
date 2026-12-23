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
import {
  buildProjectBaseUrl,
  buildProjectEndpointPath,
  buildProjectEndpointUrl,
  normalizeModelType,
} from "@/features/catalog/model-types";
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
  getMcpEndpointUrl,
  getModelClientSnippets,
  type ClientSnippet,
} from "./client-snippets";
import type { QuickConnectDomain } from "./quick-connect-context";

function maskSecret(secret: string): string {
  const trimmed = secret.trim();
  if (!trimmed) return "";
  if (trimmed.length <= 10) return "••••••••";
  return `${trimmed.slice(0, 6)}••••••${trimmed.slice(-4)}`;
}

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
  children,
}: {
  step: number;
  title: string;
  done: boolean;
  active: boolean;
  isLast?: boolean;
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
            "mb-2.5 flex items-center gap-2 text-sm font-semibold leading-6",
            !active && !done ? "text-muted-foreground" : "text-foreground",
          )}
        >
          <span>{title}</span>
        </div>
        {children}
      </div>
    </div>
  );
}

function CopyableValueRow({
  label,
  value,
  displayValue,
  mono = true,
  onCopy,
  copied,
  extra,
}: {
  label: string;
  value: string;
  displayValue?: string;
  mono?: boolean;
  onCopy: () => void;
  copied: boolean;
  extra?: React.ReactNode;
}) {
  return (
    <div className="flex items-center justify-between gap-2 rounded-lg border border-border/75 bg-muted/25 px-3 py-2">
      <div className="min-w-0 flex-1">
        <div className="text-[10px] font-medium uppercase tracking-wide text-muted-foreground">
          {label}
        </div>
        <div className={cn("truncate text-xs text-foreground", mono && "mono")}>
          {displayValue ?? value}
        </div>
      </div>
      <div className="flex shrink-0 items-center gap-1">
        {extra}
        <Button
          type="button"
          variant="ghost"
          size="icon"
          className="size-7 text-muted-foreground hover:text-foreground"
          disabled={!value}
          onClick={onCopy}
        >
          {copied ? <Check className="size-3.5 text-emerald-500" /> : <Copy className="size-3.5" />}
        </Button>
      </div>
    </div>
  );
}

function ClientIntegrationPanel({
  snippets,
  activeClientId,
  onSelectClient,
  revealKey,
  onCopyText,
  copiedId,
  emptyHint,
}: {
  snippets: ClientSnippet[];
  activeClientId: string;
  onSelectClient: (id: string) => void;
  revealKey: boolean;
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

  return (
    <div className="space-y-3">
      {/* Client Selector with Icons */}
      <div className="flex flex-wrap gap-1.5" role="tablist" aria-label={t("quickConnect.clientListAria")}>
        {snippets.map((item) => {
          const selected = item.id === active.id;
          return (
            <button
              key={item.id}
              type="button"
              role="tab"
              aria-selected={selected}
              onClick={() => {
                onSelectClient(item.id);
              }}
              className={cn(
                "inline-flex h-8 items-center gap-1.5 rounded-lg border px-2.5 text-xs font-medium transition-all focus-visible:ring-2 focus-visible:ring-ring focus-visible:outline-none",
                selected
                  ? "border-primary/50 bg-primary/10 text-foreground shadow-xs"
                  : "border-border/75 bg-background/75 text-muted-foreground hover:border-border hover:bg-accent/50 hover:text-foreground",
              )}
            >
              <ClientIcon snippet={item} size={14} />
              <span>{item.name}</span>
            </button>
          );
        })}
      </div>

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
          {active.fields && active.fields.length > 0 ? (
            <div className="space-y-1.5">
              {active.fields.map((field) => (
                <CopyableValueRow
                  key={field.label}
                  label={field.label}
                  value={field.value}
                  displayValue={field.secret && !revealKey ? maskSecret(field.value) : field.value}
                  mono={field.mono}
                  copied={copiedId === `field:${active.id}:${field.label}`}
                  onCopy={() => {
                    onCopyText(`field:${active.id}:${field.label}`, field.value);
                  }}
                />
              ))}
            </div>
          ) : null}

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
        sublabel: `/mcp/${ep.slug}`,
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
            endpointName: selectedMcpEndpoint.name,
            apiKey: displayedMcpKey,
            authMode: mcpAuthMode,
            t,
          })
        : [],
    [selectedMcpEndpoint, displayedMcpKey, mcpAuthMode, t],
  );

  const revealToggleButton = (hasKey: boolean) =>
    hasKey ? (
      <Button
        type="button"
        variant="ghost"
        size="sm"
        className="h-7 gap-1 px-2 text-[11px] text-muted-foreground hover:text-foreground"
        onClick={() => {
          setRevealKey((v) => !v);
        }}
      >
        {revealKey ? <EyeOff className="size-3.5" /> : <Eye className="size-3.5" />}
        <span>{revealKey ? t("quickConnect.hideKey") : t("quickConnect.fillKey")}</span>
      </Button>
    ) : null;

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
              >
                <div className="space-y-2.5">
                  <SearchableSelect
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
                  {selectedProject ? (
                    <div className="space-y-1.5">
                      <CopyableValueRow
                        label="Base URL"
                        value={buildProjectBaseUrl(selectedProject.slug)}
                        copied={copiedId === "model:base"}
                        onCopy={() => {
                          copyText("model:base", buildProjectBaseUrl(selectedProject.slug));
                        }}
                      />
                      <CopyableValueRow
                        label="API Key"
                        value={projectApiKey || ""}
                        displayValue={
                          projectApiKey
                            ? revealKey
                              ? projectApiKey
                              : maskSecret(projectApiKey)
                            : t("quickConnect.noKeyHint")
                        }
                        copied={copiedId === "model:key"}
                        onCopy={() => {
                          copyText("model:key", projectApiKey);
                        }}
                        extra={revealToggleButton(Boolean(projectApiKey))}
                      />
                    </div>
                  ) : null}
                </div>
              </TimelineStep>

              <TimelineStep
                step={2}
                title={t("quickConnect.model.step2Title")}
                done={Boolean(selectedCallModel)}
                active={Boolean(selectedProject) && !selectedCallModel}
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
                  {selectedProject && selectedCallModel ? (
                    <div className="flex flex-wrap items-center justify-between gap-2 rounded-lg border border-border/75 bg-muted/25 px-3 py-2">
                      <div className="flex min-w-0 items-center gap-2">
                        <Badge variant="outline" className="mono px-1.5 py-0 text-[10px] font-semibold">
                          POST
                        </Badge>
                        <code className="mono truncate text-xs text-foreground">
                          {buildProjectEndpointPath(selectedProject.slug, effectiveModelType)}
                        </code>
                      </div>
                      <div className="flex shrink-0 items-center gap-1.5">
                        <ModelTypeBadge type={effectiveModelType} compact />
                        <Button
                          type="button"
                          variant="ghost"
                          size="icon"
                          className="size-6.5 text-muted-foreground hover:text-foreground"
                          onClick={() => {
                            copyText(
                              "model:endpoint",
                              buildProjectEndpointUrl(selectedProject.slug, effectiveModelType),
                            );
                          }}
                        >
                          {copiedId === "model:endpoint" ? (
                            <Check className="size-3 text-emerald-500" />
                          ) : (
                            <Copy className="size-3" />
                          )}
                        </Button>
                      </div>
                    </div>
                  ) : null}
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
                  revealKey={revealKey}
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
              >
                <SearchableSelect
                  ariaLabel={t("quickConnect.mcp.step1Title")}
                  value={mcpEndpointId}
                  options={mcpOptions}
                  onSelect={setMcpEndpointId}
                  placeholder={t("quickConnect.mcp.selectEndpoint")}
                  searchPlaceholder={t("quickConnect.searchPlaceholder")}
                  emptyText={t("quickConnect.mcp.noEndpoints")}
                  loading={loadingMcp}
                />
              </TimelineStep>

              <TimelineStep
                step={2}
                title={t("quickConnect.mcp.step2Title")}
                done={Boolean(selectedMcpEndpoint)}
                active={Boolean(selectedMcpEndpoint)}
              >
                {selectedMcpEndpoint ? (
                  <div className="space-y-2">
                    <CopyableValueRow
                      label="Streamable HTTP URL"
                      value={getMcpEndpointUrl(selectedMcpEndpoint.slug, mcpAuthMode, mcpApiKey)}
                      displayValue={getMcpEndpointUrl(
                        selectedMcpEndpoint.slug,
                        mcpAuthMode,
                        revealKey ? mcpApiKey : maskSecret(mcpApiKey) || "YOUR_MCP_API_KEY",
                      )}
                      copied={copiedId === "mcp:url"}
                      onCopy={() => {
                        copyText(
                          "mcp:url",
                          getMcpEndpointUrl(selectedMcpEndpoint.slug, mcpAuthMode, mcpApiKey),
                        );
                      }}
                    />
                    <CopyableValueRow
                      label="API Key"
                      value={mcpApiKey}
                      displayValue={
                        mcpApiKey
                          ? revealKey
                            ? mcpApiKey
                            : maskSecret(mcpApiKey)
                          : t("quickConnect.noKeyHint")
                      }
                      copied={copiedId === "mcp:key"}
                      onCopy={() => {
                        copyText("mcp:key", mcpApiKey);
                      }}
                      extra={revealToggleButton(Boolean(mcpApiKey))}
                    />
                    {mcpAllowQueryToken ? (
                      <div className="inline-flex items-center gap-1 rounded-lg border border-border/75 bg-muted/35 p-0.5">
                        <button
                          type="button"
                          onClick={() => {
                            setMcpAuthMode("bearer");
                          }}
                          className={cn(
                            "rounded-md px-2.5 py-1 text-[11px] font-medium transition-colors",
                            mcpAuthMode === "bearer"
                              ? "bg-background text-foreground shadow-xs"
                              : "text-muted-foreground hover:text-foreground",
                          )}
                        >
                          Bearer Header
                        </button>
                        <button
                          type="button"
                          onClick={() => {
                            setMcpAuthMode("query");
                          }}
                          className={cn(
                            "rounded-md px-2.5 py-1 text-[11px] font-medium transition-colors",
                            mcpAuthMode === "query"
                              ? "bg-background text-foreground shadow-xs"
                              : "text-muted-foreground hover:text-foreground",
                          )}
                        >
                          URL ?token=
                        </button>
                      </div>
                    ) : null}
                  </div>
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
                  revealKey={revealKey}
                  copiedId={copiedId}
                  onCopyText={copyText}
                  emptyHint={t("quickConnect.mcp.selectEndpointHint")}
                />
              </TimelineStep>
            </div>
          )}
        </div>

        {/* Clean Footer Links */}
        <div className="flex flex-wrap items-center justify-between gap-2 border-t border-border/75 bg-muted/15 px-5 py-3 text-xs">
          <div className="flex flex-wrap items-center gap-3">
            {domain === "model" ? (
              <>
                <Link
                  to={selectedProject ? catalogPath("projects", { edit: selectedProject.id }) : catalogPath("projects")}
                  onClick={() => {
                    onOpenChange(false);
                  }}
                  className="inline-flex items-center gap-1 text-muted-foreground transition-colors hover:text-foreground"
                >
                  <span>{t("quickConnect.footer.manageProjects")}</span>
                  <ArrowUpRight className="size-3.5" />
                </Link>
                {selectedCallModel ? (
                  <Link
                    to={catalogPath("project-models", { edit: selectedCallModel.id })}
                    onClick={() => {
                      onOpenChange(false);
                    }}
                    className="inline-flex items-center gap-1 text-muted-foreground transition-colors hover:text-foreground"
                  >
                    <span>{t("quickConnect.footer.manageModel")}</span>
                    <ArrowUpRight className="size-3.5" />
                  </Link>
                ) : null}
              </>
            ) : (
              <Link
                to={
                  selectedMcpEndpoint
                    ? `/mcp-endpoints?edit=${encodeURIComponent(selectedMcpEndpoint.id)}`
                    : "/mcp-endpoints"
                }
                onClick={() => {
                  onOpenChange(false);
                }}
                className="inline-flex items-center gap-1 text-muted-foreground transition-colors hover:text-foreground"
              >
                <span>{t("quickConnect.footer.manageMcpEndpoints")}</span>
                <ArrowUpRight className="size-3.5" />
              </Link>
            )}
          </div>
          <Button
            type="button"
            variant="outline"
            size="sm"
            className="h-7.5 px-3 text-xs"
            onClick={() => {
              onOpenChange(false);
            }}
          >
            {t("common.close")}
          </Button>
        </div>
      </SheetContent>
    </Sheet>
  );
}
