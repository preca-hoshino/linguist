import type { TFunction } from "i18next";
import {
  buildProjectBaseUrl,
  buildProjectEndpointUrl,
  MODEL_TYPE_META,
} from "@/features/catalog/model-types";
import type { ModelType } from "@/features/catalog/types";

export interface SnippetField {
  label: string;
  value: string;
  mono?: boolean;
  secret?: boolean;
}

export interface ClientSnippet {
  id: string;
  name: string;
  iconSlug?: string;
  iconKind: "lobe" | "terminal" | "chatbox" | "vscode";
  mode: "code" | "steps";
  language?: string;
  filename?: string;
  code?: string;
  fields?: SnippetField[];
  steps?: string[];
}

export interface ModelSnippetParams {
  projectSlug: string;
  modelSlug: string;
  modelType: ModelType;
  apiKey: string;
  t: TFunction;
}

export interface McpSnippetParams {
  endpointSlug: string;
  endpointName: string;
  apiKey: string;
  authMode: "bearer" | "query";
  t: TFunction;
}

function serverNameKey(slug: string): string {
  const cleaned = slug.trim().toLowerCase().replace(/[^a-z0-9_-]+/g, "-").replace(/^-+|-+$/g, "");
  return cleaned ? `linguist-${cleaned}` : "linguist-mcp";
}

function buildPythonModelSnippet(baseUrl: string, modelSlug: string, modelType: ModelType, apiKey: string): string {
  const header = `from openai import OpenAI

client = OpenAI(
    base_url="${baseUrl}",
    api_key="${apiKey}",
)
`;
  if (modelType === "chat") {
    return `${header}
response = client.chat.completions.create(
    model="${modelSlug}",
    messages=[
        {"role": "user", "content": "Hello!"}
    ],
)
print(response.choices[0].message.content)`;
  }
  if (modelType === "embedding") {
    return `${header}
response = client.embeddings.create(
    model="${modelSlug}",
    input=["Linguist multi-model gateway"],
)
print(len(response.data[0].embedding))`;
  }
  if (modelType === "image") {
    return `${header}
response = client.images.generate(
    model="${modelSlug}",
    prompt="Minimalist isometric illustration of an AI gateway",
    size="1024x1024",
    n=1,
)
print(response.data[0].url)`;
  }
  const url = baseUrl.replace(/\/v1$/, "") + MODEL_TYPE_META[modelType].endpointSuffix;
  const body = JSON.stringify(MODEL_TYPE_META[modelType].sampleBody(modelSlug), null, 2);
  return `import requests

response = requests.post(
    "${url}",
    headers={
        "Authorization": "Bearer ${apiKey}",
        "Content-Type": "application/json",
    },
    json=${body},
    timeout=60,
)
print(response.json())`;
}

function buildNodeModelSnippet(baseUrl: string, modelSlug: string, modelType: ModelType, apiKey: string): string {
  const header = `import OpenAI from "openai";

const client = new OpenAI({
  baseURL: "${baseUrl}",
  apiKey: "${apiKey}",
});
`;
  if (modelType === "chat") {
    return `${header}
const response = await client.chat.completions.create({
  model: "${modelSlug}",
  messages: [{ role: "user", content: "Hello!" }],
});
console.log(response.choices[0]?.message?.content);`;
  }
  if (modelType === "embedding") {
    return `${header}
const response = await client.embeddings.create({
  model: "${modelSlug}",
  input: ["Linguist multi-model gateway"],
});
console.log(response.data[0]?.embedding.length);`;
  }
  if (modelType === "image") {
    return `${header}
const response = await client.images.generate({
  model: "${modelSlug}",
  prompt: "Minimalist isometric illustration of an AI gateway",
  size: "1024x1024",
  n: 1,
});
console.log(response.data[0]?.url);`;
  }
  const url = baseUrl.replace(/\/v1$/, "") + MODEL_TYPE_META[modelType].endpointSuffix;
  const body = JSON.stringify(MODEL_TYPE_META[modelType].sampleBody(modelSlug), null, 2);
  return `const response = await fetch("${url}", {
  method: "POST",
  headers: {
    Authorization: "Bearer ${apiKey}",
    "Content-Type": "application/json",
  },
  body: JSON.stringify(${body}),
});
console.log(await response.json());`;
}

export function getModelClientSnippets({
  projectSlug,
  modelSlug,
  modelType,
  apiKey,
  t,
}: ModelSnippetParams): ClientSnippet[] {
  const baseUrl = buildProjectBaseUrl(projectSlug);
  const endpointUrl = buildProjectEndpointUrl(projectSlug, modelType);
  const bodyJson = JSON.stringify(MODEL_TYPE_META[modelType].sampleBody(modelSlug), null, 2);
  const providerHost = baseUrl.replace(/\/v1$/, "");
  const commonFields: SnippetField[] = [
    { label: "Base URL", value: baseUrl, mono: true },
    { label: "API Key", value: apiKey, mono: true, secret: true },
    { label: t("quickConnect.fields.modelId"), value: modelSlug, mono: true },
  ];

  const list: ClientSnippet[] = [
    {
      id: "curl",
      name: "cURL",
      iconKind: "terminal",
      mode: "code",
      language: "bash",
      filename: "terminal",
      code: `curl -X POST "${endpointUrl}" \\\n  -H "Authorization: Bearer ${apiKey}" \\\n  -H "Content-Type: application/json" \\\n  -d '${bodyJson}'`,
    },
    {
      id: "openai-python",
      name: "Python",
      iconSlug: "openai",
      iconKind: "lobe",
      mode: "code",
      language: "python",
      filename: "main.py",
      code: buildPythonModelSnippet(baseUrl, modelSlug, modelType, apiKey),
    },
    {
      id: "openai-node",
      name: "Node.js",
      iconSlug: "openai",
      iconKind: "lobe",
      mode: "code",
      language: "typescript",
      filename: "index.ts",
      code: buildNodeModelSnippet(baseUrl, modelSlug, modelType, apiKey),
    },
  ];

  if (modelType === "chat") {
    list.push(
      {
        id: "cherrystudio",
        name: "Cherry Studio",
        iconSlug: "cherrystudio-color",
        iconKind: "lobe",
        mode: "steps",
        fields: commonFields,
        steps: [
          t("quickConnect.modelSteps.cherry1"),
          t("quickConnect.modelSteps.cherry2"),
          t("quickConnect.modelSteps.cherry3", { model: modelSlug }),
        ],
      },
      {
        id: "lobechat",
        name: "LobeChat",
        iconSlug: "lobehub-color",
        iconKind: "lobe",
        mode: "steps",
        fields: commonFields,
        steps: [
          t("quickConnect.modelSteps.lobe1"),
          t("quickConnect.modelSteps.lobe2"),
          t("quickConnect.modelSteps.lobe3", { model: modelSlug }),
        ],
      },
      {
        id: "chatbox",
        name: "ChatBox",
        iconKind: "chatbox",
        mode: "steps",
        fields: commonFields,
        steps: [
          t("quickConnect.modelSteps.chatbox1"),
          t("quickConnect.modelSteps.chatbox2"),
          t("quickConnect.modelSteps.chatbox3", { model: modelSlug }),
        ],
      },
      {
        id: "cursor",
        name: "Cursor",
        iconSlug: "cursor",
        iconKind: "lobe",
        mode: "steps",
        fields: commonFields,
        steps: [
          t("quickConnect.modelSteps.cursor1"),
          t("quickConnect.modelSteps.cursor2"),
          t("quickConnect.modelSteps.cursor3", { model: modelSlug }),
        ],
      },
      {
        id: "cline",
        name: "Cline",
        iconSlug: "cline",
        iconKind: "lobe",
        mode: "steps",
        fields: commonFields,
        steps: [
          t("quickConnect.modelSteps.cline1"),
          t("quickConnect.modelSteps.cline2"),
          t("quickConnect.modelSteps.cline3", { model: modelSlug }),
        ],
      },
      {
        id: "codex",
        name: "Codex CLI",
        iconSlug: "codex-color",
        iconKind: "lobe",
        mode: "code",
        language: "toml",
        filename: "~/.codex/config.toml",
        code: `model = "${modelSlug}"
model_provider = "linguist"

[model_providers.linguist]
name = "Linguist (${projectSlug})"
base_url = "${baseUrl}"
wire_api = "chat"
env_key = "LINGUIST_API_KEY"

# export LINGUIST_API_KEY="${apiKey}"`,
      },
      {
        id: "claudecode",
        name: "Claude Code",
        iconSlug: "claudecode-color",
        iconKind: "lobe",
        mode: "code",
        language: "bash",
        filename: "terminal",
        code: `export ANTHROPIC_BASE_URL="${providerHost}"
export ANTHROPIC_AUTH_TOKEN="${apiKey}"
claude --model "${modelSlug}"`,
      },
    );
  }

  if (modelType === "embedding" || modelType === "rerank") {
    list.push(
      {
        id: "dify",
        name: "Dify",
        iconSlug: "dify-color",
        iconKind: "lobe",
        mode: "steps",
        fields: [
          { label: t("quickConnect.fields.endpointUrl"), value: endpointUrl, mono: true },
          ...commonFields,
        ],
        steps: [
          t("quickConnect.modelSteps.dify1"),
          t("quickConnect.modelSteps.dify2", { type: modelType }),
          t("quickConnect.modelSteps.dify3", { model: modelSlug }),
        ],
      },
      {
        id: "langchain",
        name: "LangChain",
        iconSlug: "langchain-color",
        iconKind: "lobe",
        mode: "code",
        language: "python",
        filename: "langchain_example.py",
        code:
          modelType === "embedding"
            ? `from langchain_openai import OpenAIEmbeddings

embeddings = OpenAIEmbeddings(
    model="${modelSlug}",
    openai_api_base="${baseUrl}",
    openai_api_key="${apiKey}",
)
vec = embeddings.embed_query("Linguist gateway")
print(len(vec))`
            : `import requests

resp = requests.post(
    "${endpointUrl}",
    headers={"Authorization": "Bearer ${apiKey}"},
    json=${bodyJson},
    timeout=30,
)
print(resp.json())`,
      },
    );
  }

  return list;
}

export function getMcpEndpointUrl(endpointSlug: string, authMode: "bearer" | "query", apiKey?: string): string {
  const origin = typeof window !== "undefined" ? window.location.origin : "http://localhost:9527";
  const base = `${origin}/mcp/${endpointSlug.trim() || "{slug}"}`;
  if (authMode === "query" && apiKey) {
    return `${base}?token=${encodeURIComponent(apiKey)}`;
  }
  return base;
}

export function getMcpClientSnippets({
  endpointSlug,
  endpointName,
  apiKey,
  authMode,
  t,
}: McpSnippetParams): ClientSnippet[] {
  const nameKey = serverNameKey(endpointSlug);
  const rawUrl = getMcpEndpointUrl(endpointSlug, "bearer");
  const effectiveUrl = getMcpEndpointUrl(endpointSlug, authMode, apiKey);
  const headersBlock =
    authMode === "bearer"
      ? { Authorization: `Bearer ${apiKey}` }
      : undefined;

  const cursorConfig = {
    mcpServers: {
      [nameKey]: {
        url: effectiveUrl,
        ...(headersBlock ? { headers: headersBlock } : {}),
      },
    },
  };

  const vscodeConfig = {
    servers: {
      [nameKey]: {
        type: "http",
        url: effectiveUrl,
        ...(headersBlock ? { headers: headersBlock } : {}),
      },
    },
  };

  const claudeDesktopConfig = {
    mcpServers: {
      [nameKey]: {
        command: "npx",
        args:
          authMode === "bearer"
            ? ["-y", "mcp-remote", rawUrl, "--header", `Authorization: Bearer ${apiKey}`]
            : ["-y", "mcp-remote", effectiveUrl],
      },
    },
  };

  const codexToml =
    authMode === "bearer"
      ? `[mcp_servers.${nameKey.replace(/-/g, "_")}]
url = "${rawUrl}"
bearer_token_env_var = "LINGUIST_MCP_TOKEN"

# export LINGUIST_MCP_TOKEN="${apiKey}"`
      : `[mcp_servers.${nameKey.replace(/-/g, "_")}]
url = "${effectiveUrl}"`;

  const claudeCodeCmd =
    authMode === "bearer"
      ? `claude mcp add --transport http ${nameKey} "${rawUrl}" \\\n  --header "Authorization: Bearer ${apiKey}"`
      : `claude mcp add --transport http ${nameKey} "${effectiveUrl}"`;

  const curlCmd =
    authMode === "bearer"
      ? `curl -X POST "${rawUrl}" \\\n  -H "Authorization: Bearer ${apiKey}" \\\n  -H "Content-Type: application/json" \\\n  -d '{"jsonrpc":"2.0","id":1,"method":"tools/list","params":{}}'`
      : `curl -X POST "${effectiveUrl}" \\\n  -H "Content-Type: application/json" \\\n  -d '{"jsonrpc":"2.0","id":1,"method":"tools/list","params":{}}'`;

  const mcpFields: SnippetField[] = [
    { label: t("quickConnect.fields.mcpName"), value: endpointName || nameKey, mono: false },
    { label: t("quickConnect.fields.mcpUrl"), value: effectiveUrl, mono: true },
    ...(authMode === "bearer"
      ? [{ label: "Authorization", value: `Bearer ${apiKey}`, mono: true, secret: true }]
      : []),
  ];

  return [
    {
      id: "curl",
      name: "cURL",
      iconKind: "terminal",
      mode: "code",
      language: "bash",
      filename: "terminal",
      code: curlCmd,
    },
    {
      id: "claudecode",
      name: "Claude Code",
      iconSlug: "claudecode-color",
      iconKind: "lobe",
      mode: "code",
      language: "bash",
      filename: "terminal",
      code: claudeCodeCmd,
    },
    {
      id: "cursor",
      name: "Cursor",
      iconSlug: "cursor",
      iconKind: "lobe",
      mode: "code",
      language: "json",
      filename: ".cursor/mcp.json",
      code: JSON.stringify(cursorConfig, null, 2),
    },
    {
      id: "claude-desktop",
      name: "Claude Desktop",
      iconSlug: "claude-color",
      iconKind: "lobe",
      mode: "code",
      language: "json",
      filename: "claude_desktop_config.json",
      code: JSON.stringify(claudeDesktopConfig, null, 2),
    },
    {
      id: "codex",
      name: "Codex CLI",
      iconSlug: "codex-color",
      iconKind: "lobe",
      mode: "code",
      language: "toml",
      filename: "~/.codex/config.toml",
      code: codexToml,
    },
    {
      id: "vscode",
      name: "VS Code",
      iconKind: "vscode",
      mode: "code",
      language: "json",
      filename: ".vscode/mcp.json",
      code: JSON.stringify(vscodeConfig, null, 2),
    },
    {
      id: "cherrystudio",
      name: "Cherry Studio",
      iconSlug: "cherrystudio-color",
      iconKind: "lobe",
      mode: "steps",
      fields: mcpFields,
      steps: [
        t("quickConnect.mcpSteps.cherry1"),
        t("quickConnect.mcpSteps.cherry2"),
        t("quickConnect.mcpSteps.cherry3"),
      ],
    },
  ];
}
