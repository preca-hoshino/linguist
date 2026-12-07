import type { CatalogResource, IconCatalogItem, IconVariant } from "./types";

export type IconFilterMode = "recommended" | "color" | "mono" | "all";

const FEATURED_BASE_ORDER = [
  "openai",
  "claude",
  "anthropic",
  "gemini",
  "google",
  "deepseek",
  "qwen",
  "kimi",
  "moonshot",
  "zhipu",
  "chatglm",
  "minimax",
  "doubao",
  "volcengine",
  "alibabacloud",
  "bailian",
  "grok",
  "xai",
  "meta",
  "mistral",
  "openrouter",
  "copilot",
  "githubcopilot",
  "ollama",
  "vllm",
  "azure",
  "bedrock",
  "vertexai",
  "huggingface",
  "cohere",
  "perplexity",
  "hunyuan",
  "xiaomi",
  "baichuan",
  "yi",
  "stepfun",
  "spark",
  "wenxin",
  "siliconcloud",
  "together",
  "groq",
  "fireworks",
  "cloudflare",
  "workersai",
] as const;

const FEATURED_RANK = new Map<string, number>(
  FEATURED_BASE_ORDER.map((base, index) => [base, index]),
);

const ICON_ALIAS_MAP: Record<string, readonly string[]> = {
  deepseek: ["深度", "深度求索", "ds", "r1", "v3"],
  qwen: ["千问", "通义", "通义千问", "qwq"],
  alibabacloud: ["阿里云", "百炼", "阿里", "aliyun", "bailian"],
  bailian: ["百炼", "阿里云", "阿里"],
  zhipu: ["智谱", "清言", "glm", "chatglm"],
  chatglm: ["智谱", "glm"],
  kimi: ["月之暗面", "moonshot"],
  moonshot: ["月之暗面", "kimi"],
  doubao: ["豆包", "字节", "火山"],
  volcengine: ["火山", "火山引擎", "字节", "方舟", "ark"],
  hunyuan: ["混元", "腾讯", "tencent"],
  xiaomi: ["小米", "mimo"],
  minimax: ["海螺", "abab"],
  wenxin: ["文心", "百度", "ernie"],
  spark: ["星火", "讯飞"],
  baichuan: ["百川"],
  yi: ["零一万物", "01"],
  stepfun: ["阶跃星辰", "跃问"],
  openai: ["gpt", "o1", "o3", "o4", "codex", "chatgpt", "sora"],
  claude: ["anthropic", "sonnet", "opus", "haiku"],
  anthropic: ["claude"],
  gemini: ["google", "bard", "aistudio"],
  grok: ["xai", "马斯克"],
  copilot: ["github", "coding"],
  openrouter: ["路由", "聚合"],
};

export function inferPreviewIcon(
  resource: CatalogResource,
  slug: string,
  name: string,
  parentIcon?: string,
): string {
  const probe = `${slug} ${name}`.toLowerCase();

  if (resource === "providers") {
    if (probe.includes("deepseek") || name.includes("深度求索")) return "deepseek-color";
    if (probe.includes("opencode")) return "opencode";
    if (
      probe.includes("bailian") ||
      probe.includes("aliyun") ||
      probe.includes("alibaba") ||
      name.includes("百炼")
    ) {
      return "alibabacloud-color";
    }
    if (probe.includes("antigravity") || probe.includes("gemini")) return "gemini-color";
    if (probe.includes("codex") || probe.includes("openai")) return "openai";
    if (probe.includes("oproxy") || probe.includes("claude")) return "claude-color";
    if (probe.includes("lonnet")) return "qwen-color";
    return slug.trim().toLowerCase();
  }

  if (resource === "projects") {
    return "copilot-color";
  }

  if (resource === "routes") {
    return "openrouter";
  }

  if (probe.includes("deepseek")) return "deepseek-color";
  if (probe.includes("qwen")) return "qwen-color";
  if (probe.includes("kimi")) return "kimi-color";
  if (probe.includes("minimax")) return "minimax-color";
  if (probe.includes("glm") || probe.includes("zhipu")) return "zhipu-color";
  if (probe.includes("mimo") || probe.includes("xiaomi")) return "xiaomi-color";
  if (probe.startsWith("hy") || probe.includes(" hy") || probe.includes("hunyuan")) {
    return "hunyuan-color";
  }
  if (probe.includes("gpt") || probe.includes("codex") || probe.startsWith("o3")) {
    return "openai";
  }
  if (probe.includes("grok")) return "grok";
  if (probe.includes("gemini")) return "gemini-color";
  if (probe.includes("claude")) return "claude-color";
  if (probe.includes("longcat")) return "longcat-color";

  return parentIcon?.trim() || "";
}

function compareFeaturedIcons(a: IconCatalogItem, b: IconCatalogItem): number {
  const rankA = FEATURED_RANK.get(a.baseName) ?? Number.MAX_SAFE_INTEGER;
  const rankB = FEATURED_RANK.get(b.baseName) ?? Number.MAX_SAFE_INTEGER;
  if (rankA !== rankB) return rankA - rankB;
  return a.slug.localeCompare(b.slug);
}

export function buildRecommendedIcons(icons: readonly IconCatalogItem[]): IconCatalogItem[] {
  const bestByBase = new Map<string, IconCatalogItem>();
  for (const item of icons) {
    if (item.variant === "text") continue;
    const existing = bestByBase.get(item.baseName);
    if (!existing) {
      bestByBase.set(item.baseName, item);
      continue;
    }
    if (existing.variant !== "color" && item.variant === "color") {
      bestByBase.set(item.baseName, item);
    }
  }
  return Array.from(bestByBase.values()).sort(compareFeaturedIcons);
}

export function filterAndSortIcons(
  icons: readonly IconCatalogItem[],
  mode: IconFilterMode,
  query: string,
): IconCatalogItem[] {
  let baseList: IconCatalogItem[];
  if (mode === "recommended") {
    baseList = buildRecommendedIcons(icons);
  } else if (mode === "all") {
    baseList = [...icons].sort(compareFeaturedIcons);
  } else {
    const targetVariant: IconVariant = mode;
    baseList = icons
      .filter((item) => item.variant === targetVariant)
      .sort(compareFeaturedIcons);
  }

  const trimmed = query.trim().toLowerCase();
  if (!trimmed) return baseList;

  const terms = trimmed.split(/\s+/).filter(Boolean);
  return baseList.filter((item) => {
    const aliases = ICON_ALIAS_MAP[item.baseName] ?? [];
    const haystack = [item.slug, item.name, item.baseName, ...aliases]
      .join(" ")
      .toLowerCase();
    return terms.every((term) => haystack.includes(term));
  });
}
