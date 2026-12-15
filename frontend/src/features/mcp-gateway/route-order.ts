export function moveRoute<T extends { id: string }>(items: readonly T[], fromId: string, toId: string): T[] | null {
  const from = items.findIndex((item) => item.id === fromId);
  const to = items.findIndex((item) => item.id === toId);
  if (from < 0 || to < 0 || from === to) return null;
  const result = [...items];
  const [moved] = result.splice(from, 1);
  if (!moved) return null;
  result.splice(to, 0, moved);
  return result;
}
