import { Fragment, useCallback, useEffect, useMemo, useState } from "react";
import { useTranslation } from "react-i18next";
import { BrowserRouter, Navigate, Route, Routes } from "react-router";
import { AuthContext } from "@/context/auth-provider";
import { PreferencesProvider } from "@/context/preferences-provider";
import { ThemeProvider } from "@/context/theme-provider";
import { AuthenticatedLayout } from "@/components/layout/authenticated-layout";
import { Toaster } from "@/components/ui/sonner";
import { TooltipProvider } from "@/components/ui/tooltip";
import { fetchAuthMe, postLogout, type AuthSession } from "@/features/auth/api";
import { SignInPage } from "@/features/auth/sign-in";
import { CatalogPage } from "@/features/catalog";
import { CatalogDetailPage } from "@/features/catalog/detail-page";
import { CATALOG_RESOURCES, catalogListPath, type CatalogResource } from "@/features/catalog/types";
import { DashboardPage } from "@/features/dashboard";
import { RequestLogsPage } from "@/features/logs";
import { ModelLogDetailPage } from "@/features/logs/detail-page";
import { McpEndpointDetailPage, McpRouteDetailPage, McpServerDetailPage } from "@/features/mcp-gateway/detail-page";
import { McpEndpointsPage } from "@/features/mcp-gateway/endpoints-page";
import { McpRoutesPage } from "@/features/mcp-gateway/routes-page";
import { McpServersPage } from "@/features/mcp-gateway/servers-page";
import { McpLogsPage } from "@/features/mcp-logs";
import { McpLogDetailPage } from "@/features/mcp-logs/detail-page";
import { ScriptLogsPage } from "@/features/script-logs";
import { DataMonitoringPage } from "@/features/monitoring";
import { SettingsPage } from "@/features/settings";
import { AccountSettings } from "@/features/settings/account";
import { AppearanceSettings } from "@/features/settings/appearance";
import { HealthSettings } from "@/features/settings/health";
import { McpSettings } from "@/features/settings/mcp";
import { PreferencesSettings } from "@/features/settings/preferences";

const resources: readonly CatalogResource[] = CATALOG_RESOURCES;

type AuthState = "loading" | "authenticated" | "unauthenticated" | "unavailable";

export function App() {
  const { t } = useTranslation();
  const [authState, setAuthState] = useState<AuthState>("loading");
  const [session, setSession] = useState<AuthSession | null>(null);

  useEffect(() => {
    const controller = new AbortController();
    void fetchAuthMe(controller.signal)
      .then((result) => {
        if (controller.signal.aborted) return;
        if (result.status === "authenticated") {
          setSession(result.session);
          setAuthState("authenticated");
        } else {
          setSession(null);
          setAuthState(result.status);
        }
      })
      .catch(() => {
        if (controller.signal.aborted) return;
        setSession(null);
        setAuthState("unavailable");
      });
    return () => {
      controller.abort();
    };
  }, []);

  const handleUnauthorized = useCallback(() => {
    setSession(null);
    setAuthState("unauthenticated");
  }, []);

  const logout = useCallback(async () => {
    const csrfToken = session?.csrfToken ?? "";
    try {
      if (csrfToken) {
        await postLogout(csrfToken);
      }
    } finally {
      setSession(null);
      setAuthState("unauthenticated");
    }
  }, [session?.csrfToken]);

  const authValue = useMemo(
    () => ({
      user: session
        ? {
            subject: session.subject,
            email: session.email,
            displayName: session.displayName,
            avatarUrl: session.avatarUrl,
          }
        : null,
      csrfToken: session?.csrfToken ?? "",
      expiresAt: session?.expiresAt ?? null,
      logout,
      handleUnauthorized,
    }),
    [session, logout, handleUnauthorized],
  );

  return (
    <ThemeProvider>
      <PreferencesProvider>
        <TooltipProvider delayDuration={150}>
          <BrowserRouter>
            <AuthContext.Provider value={authValue}>
              {authState === "loading" ? (
                <main className="grid h-svh place-items-center bg-background">
                  <p className="text-sm text-muted-foreground" role="status">
                    {t("auth.checkingSession")}
                  </p>
                </main>
              ) : authState !== "authenticated" ? (
                <SignInPage authUnavailable={authState === "unavailable"} />
              ) : (
                <AuthenticatedLayout>
                  <Routes>
                    <Route path="/" element={<DashboardPage />} />
                    <Route path="/data" element={<DataMonitoringPage />} />
                    <Route path="/model-logs" element={<RequestLogsPage />} />
                    <Route path="/model-logs/:requestUid" element={<ModelLogDetailPage />} />
                    <Route path="/mcp-logs" element={<McpLogsPage />} />
                    <Route path="/mcp-logs/:requestUid" element={<McpLogDetailPage />} />
                    <Route path="/mcp-servers" element={<McpServersPage />} />
                    <Route path="/mcp-servers/:id" element={<McpServerDetailPage />} />
                    <Route path="/mcp-endpoints" element={<McpEndpointsPage />} />
                    <Route path="/mcp-endpoints/:id" element={<McpEndpointDetailPage />} />
                    <Route path="/mcp-routes" element={<McpRoutesPage />} />
                    <Route path="/mcp-routes/:id" element={<McpRouteDetailPage />} />
                    <Route path="/script-logs" element={<ScriptLogsPage />} />
                    {resources.map((resource) => (
                      <Fragment key={resource}>
                        <Route
                          path={catalogListPath(resource)}
                          element={<CatalogPage key={resource} resource={resource} />}
                        />
                        <Route
                          path={`${catalogListPath(resource)}/:id`}
                          element={<CatalogDetailPage key={resource} resource={resource} />}
                        />
                        <Route
                          path={`/${resource}`}
                          element={<Navigate replace to={catalogListPath(resource)} />}
                        />
                      </Fragment>
                    ))}
                    <Route path="/settings" element={<SettingsPage />}>
                      <Route index element={<AppearanceSettings />} />
                      <Route path="preferences" element={<PreferencesSettings />} />
                      <Route path="account" element={<AccountSettings />} />
                      <Route
                        path="system"
                        element={<Navigate replace to="/data?scope=core&tab=storage" />}
                      />
                      <Route path="mcp" element={<McpSettings />} />
                      <Route path="health" element={<HealthSettings />} />
                      <Route path="*" element={<Navigate replace to="/settings" />} />
                    </Route>
                    <Route path="*" element={<Navigate replace to="/" />} />
                  </Routes>
                </AuthenticatedLayout>
              )}
              <Toaster position="top-right" richColors closeButton />
            </AuthContext.Provider>
          </BrowserRouter>
        </TooltipProvider>
      </PreferencesProvider>
    </ThemeProvider>
  );
}

export default App;
