import {
  ArrowUpDown,
  Binary,
  Image as ImageIcon,
  MessageSquare,
  ShieldCheck,
  type LucideIcon,
} from "lucide-react";
import type { ModelType } from "./types";

export interface ModelTypeMeta {
  value: ModelType;
  icon: LucideIcon;
  endpointSuffix: string;
  defaultUpstreamSuffix: string;
  allowsStreaming: boolean;
  /** Subtle un-capsuled foreground tint for clean inline text + icon badges. */
  textClass: string;
  activeTabClass: string;
  dotClass: string;
  sampleBody: (modelSlug: string) => Record<string, unknown>;
}

export const MODEL_TYPE_LIST: readonly ModelType[] = [
  "chat",
  "rerank",
  "embedding",
  "decision",
  "image",
] as const;

export const MODEL_TYPE_META: Record<ModelType, ModelTypeMeta> = {
  chat: {
    value: "chat",
    icon: MessageSquare,
    endpointSuffix: "/v1/chat/completions",
    defaultUpstreamSuffix: "/chat/completions",
    allowsStreaming: true,
    textClass: "text-blue-600 dark:text-blue-400",
    activeTabClass:
      "border-blue-500/40 bg-blue-500/10 text-blue-700 dark:text-blue-300",
    dotClass: "bg-blue-500",
    sampleBody: (model) => ({
      model,
      messages: [{ role: "user", content: "Hello! Summarize Linguist multi-model routing in one sentence." }],
      stream: false,
    }),
  },
  rerank: {
    value: "rerank",
    icon: ArrowUpDown,
    endpointSuffix: "/v1/rerank",
    defaultUpstreamSuffix: "/rerank",
    allowsStreaming: false,
    textClass: "text-amber-600 dark:text-amber-400",
    activeTabClass:
      "border-amber-500/40 bg-amber-500/10 text-amber-700 dark:text-amber-300",
    dotClass: "bg-amber-500",
    sampleBody: (model) => ({
      model,
      query: "How does Linguist handle failover across rerank providers?",
      documents: [
        "Linguist supports declarative zero-VM failover chains and health checks.",
        "Unrelated weather forecast for tomorrow.",
      ],
      top_n: 2,
    }),
  },
  embedding: {
    value: "embedding",
    icon: Binary,
    endpointSuffix: "/v1/embeddings",
    defaultUpstreamSuffix: "/embeddings",
    allowsStreaming: false,
    textClass: "text-emerald-600 dark:text-emerald-400",
    activeTabClass:
      "border-emerald-500/40 bg-emerald-500/10 text-emerald-700 dark:text-emerald-300",
    dotClass: "bg-emerald-500",
    sampleBody: (model) => ({
      model,
      input: ["Linguist multi-model gateway", "Semantic search vector embedding"],
    }),
  },
  decision: {
    value: "decision",
    icon: ShieldCheck,
    endpointSuffix: "/v1/decisions",
    defaultUpstreamSuffix: "/decisions",
    allowsStreaming: false,
    textClass: "text-purple-600 dark:text-purple-400",
    activeTabClass:
      "border-purple-500/40 bg-purple-500/10 text-purple-700 dark:text-purple-300",
    dotClass: "bg-purple-500",
    sampleBody: (model) => ({
      model,
      input: "Evaluate user intent priority for production billing support ticket.",
      labels: ["billing_urgent", "general_inquiry", "spam"],
    }),
  },
  image: {
    value: "image",
    icon: ImageIcon,
    endpointSuffix: "/v1/images/generations",
    defaultUpstreamSuffix: "/images/generations",
    allowsStreaming: false,
    textClass: "text-pink-600 dark:text-pink-400",
    activeTabClass:
      "border-pink-500/40 bg-pink-500/10 text-pink-700 dark:text-pink-300",
    dotClass: "bg-pink-500",
    sampleBody: (model) => ({
      model,
      prompt: "Minimalist isometric illustration of a glowing multi-model API router, studio lighting",
      size: "1024x1024",
      n: 1,
    }),
  },
};

export function isModelType(value: string | null | undefined): value is ModelType {
  return (
    value === "chat" ||
    value === "rerank" ||
    value === "embedding" ||
    value === "decision" ||
    value === "image"
  );
}

export function normalizeModelType(value: string | null | undefined): ModelType {
  return isModelType(value) ? value : "chat";
}

export function buildProjectBaseUrl(projectSlug: string): string {
  const origin = typeof window !== "undefined" ? window.location.origin : "http://localhost:9527";
  return `${origin}/model/${projectSlug.trim() || "{slug}"}/v1`;
}

export function buildProjectEndpointUrl(projectSlug: string, modelType: ModelType): string {
  const origin = typeof window !== "undefined" ? window.location.origin : "http://localhost:9527";
  const slug = projectSlug.trim() || "{slug}";
  return `${origin}/model/${slug}${MODEL_TYPE_META[modelType].endpointSuffix}`;
}

export function buildProjectEndpointPath(projectSlug: string, modelType: ModelType): string {
  const slug = projectSlug.trim() || "{slug}";
  return `/model/${slug}${MODEL_TYPE_META[modelType].endpointSuffix}`;
}

export function buildCurlExample(
  projectSlug: string,
  modelType: ModelType,
  modelSlug: string,
  apiKey?: string,
): string {
  const url = buildProjectEndpointUrl(projectSlug, modelType);
  const key = apiKey?.trim() || "YOUR_PROJECT_API_KEY";
  const body = JSON.stringify(MODEL_TYPE_META[modelType].sampleBody(modelSlug || "your-model"), null, 2);
  return `curl -X POST "${url}" \\\n  -H "Authorization: Bearer ${key}" \\\n  -H "Content-Type: application/json" \\\n  -d '${body}'`;
}
