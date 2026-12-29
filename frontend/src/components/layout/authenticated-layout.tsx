import { getCookie } from "@/lib/cookies";
import { cn } from "@/lib/utils";
import { LayoutProvider } from "@/context/layout-provider";
import { RealtimeProvider } from "@/context/realtime-provider";
import { SearchProvider } from "@/context/search-provider";
import { SidebarInset, SidebarProvider } from "@/components/ui/sidebar";
import { AppSidebar } from "@/components/layout/app-sidebar";
import { QuickConnectProvider } from "@/components/quick-connect/quick-connect-provider";
import { SkipToMain } from "@/components/skip-to-main";

export function AuthenticatedLayout({ children }: { children: React.ReactNode }) {
  const defaultOpen = getCookie("sidebar_state") !== "false";

  return (
    <RealtimeProvider>
      <SearchProvider>
        <LayoutProvider>
          <QuickConnectProvider>
            <SidebarProvider defaultOpen={defaultOpen}>
              <SkipToMain />
              <AppSidebar />
              <SidebarInset
                className={cn(
                  "@container/content",
                  "has-data-[layout=fixed]:h-svh",
                  "has-data-[layout=fixed]:overflow-hidden",
                  "peer-data-[variant=inset]:has-data-[layout=fixed]:h-[calc(100svh-(var(--spacing)*4))]",
                )}
              >
                {children}
              </SidebarInset>
            </SidebarProvider>
          </QuickConnectProvider>
        </LayoutProvider>
      </SearchProvider>
    </RealtimeProvider>
  );
}
