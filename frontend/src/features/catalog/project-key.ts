/** Creates a project bearer key with 256 bits of cryptographically secure randomness. */
export function generateProjectKey(): string {
  const bytes = crypto.getRandomValues(new Uint8Array(32));
  const base64 = btoa(String.fromCharCode(...bytes));
  const suffix = base64.replaceAll("+", "-").replaceAll("/", "_").replace(/=+$/, "");
  return `lin-model-${suffix}`;
}
