import { useCallback, useMemo, useState } from "react";
import { QuickConnectContext, type QuickConnectContextValue, type QuickConnectDomain } from "./quick-connect-context";
import { QuickConnectDrawer } from "./quick-connect-drawer";

export function QuickConnectProvider({ children }: { children: React.ReactNode }) {
  const [open, setOpen] = useState(false);
  const [domain, setDomain] = useState<QuickConnectDomain>("model");

  const openQuickConnect = useCallback((nextDomain?: QuickConnectDomain) => {
    if (nextDomain) setDomain(nextDomain);
    setOpen(true);
  }, []);

  const value = useMemo<QuickConnectContextValue>(
    () => ({ open, domain, setOpen, setDomain, openQuickConnect }),
    [open, domain, openQuickConnect],
  );

  return (
    <QuickConnectContext.Provider value={value}>
      {children}
      <QuickConnectDrawer open={open} domain={domain} onOpenChange={setOpen} onDomainChange={setDomain} />
    </QuickConnectContext.Provider>
  );
}
