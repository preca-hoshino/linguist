/** Creates a bearer key with the given prefix and 256 bits of CSPRNG entropy. */
function generatePrefixedKey(prefix: string): string {
  const bytes = crypto.getRandomValues(new Uint8Array(32));
  const base64 = btoa(String.fromCharCode(...bytes));
  const suffix = base64.replaceAll("+", "-").replaceAll("/", "_").replace(/=+$/, "");
  return `${prefix}${suffix}`;
}

/** Creates a model project bearer key (`lin-model-...`) with 256 bits of randomness. */
export function generateProjectKey(): string {
  return generatePrefixedKey("lin-model-");
}

/** Creates an MCP endpoint bearer key (`lin-mcp-...`) with 256 bits of randomness. */
export function generateMcpEndpointKey(): string {
  return generatePrefixedKey("lin-mcp-");
}
