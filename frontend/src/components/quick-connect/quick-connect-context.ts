import { createContext, useContext } from "react";

export type QuickConnectDomain = "model" | "mcp";

export interface QuickConnectContextValue {
  open: boolean;
  domain: QuickConnectDomain;
  setOpen: (open: boolean) => void;
  setDomain: (domain: QuickConnectDomain) => void;
  openQuickConnect: (domain?: QuickConnectDomain) => void;
}

export const QuickConnectContext = createContext<QuickConnectContextValue | null>(null);

export function useQuickConnect(): QuickConnectContextValue {
  const ctx = useContext(QuickConnectContext);
  if (!ctx) {
    throw new Error("useQuickConnect must be used within QuickConnectProvider");
  }
  return ctx;
}
