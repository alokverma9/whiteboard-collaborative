import type { QueryClient } from "@tanstack/react-query";
import { BrowserRouter, Route, Routes } from "react-router";
import { ErrorBoundary } from "../components/error-boundary";
import { ToastProvider } from "../components/ui/toast";
import { TooltipProvider } from "../components/ui/tooltip";
import { BoardsDashboard } from "../features/boards/boards-dashboard";
import { BoardEditorPage } from "../features/editor/board-editor-page";
import { LandingPage } from "../features/marketing/landing-page";
import { PricingPage } from "../features/marketing/pricing-page";
import { PrivacyPage } from "../features/marketing/privacy-page";
import { ShareRedeemPage } from "../features/sharing/share-redeem-page";
import { WorkspacesPage } from "../features/workspaces/workspaces-page";
import { ApiProvider } from "../lib/api/api-provider";
import type { ApiClient } from "../lib/api/client";
import type { AuthSession } from "../lib/auth/auth-context";
import { AuthProvider } from "../lib/auth/clerk-auth-provider";
import { ThemeProvider } from "../lib/theme/theme-provider";
import { AppShell } from "./app-shell";
import { SignInPage, SignUpPage } from "./auth-pages";
import { NotFoundPage } from "./not-found-page";
import { ProtectedRoute } from "./protected-route";

export function AppRoutes() {
  return (
    <Routes>
      <Route element={<AppShell />}>
        <Route path="/" element={<LandingPage />} />
        <Route path="/pricing" element={<PricingPage />} />
        <Route path="/privacy" element={<PrivacyPage />} />
        <Route path="/sign-in/*" element={<SignInPage />} />
        <Route path="/sign-up/*" element={<SignUpPage />} />
        <Route element={<ProtectedRoute />}>
          <Route path="/boards" element={<BoardsDashboard />} />
          <Route path="/workspaces" element={<WorkspacesPage />} />
          <Route path="/b/:id" element={<BoardEditorPage />} />
          <Route path="/s/:token" element={<ShareRedeemPage />} />
        </Route>
        <Route path="*" element={<NotFoundPage />} />
      </Route>
    </Routes>
  );
}

export interface AppProvidersProps {
  children: React.ReactNode;
  authSession?: AuthSession;
  apiClient?: ApiClient;
  queryClient?: QueryClient;
}

export function AppProviders({ children, authSession, apiClient, queryClient }: AppProvidersProps) {
  return (
    <ErrorBoundary>
      <ThemeProvider>
        <AuthProvider {...(authSession !== undefined ? { sessionOverride: authSession } : {})}>
          <ApiProvider
            {...(apiClient !== undefined ? { client: apiClient } : {})}
            {...(queryClient !== undefined ? { queryClient } : {})}
          >
            <TooltipProvider>
              <ToastProvider>{children}</ToastProvider>
            </TooltipProvider>
          </ApiProvider>
        </AuthProvider>
      </ThemeProvider>
    </ErrorBoundary>
  );
}

export function App() {
  return (
    <AppProviders>
      <BrowserRouter>
        <AppRoutes />
      </BrowserRouter>
    </AppProviders>
  );
}
