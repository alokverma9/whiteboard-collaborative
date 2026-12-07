import type { QueryClient } from "@tanstack/react-query";
import { BrowserRouter, Route, Routes } from "react-router";
import { ErrorBoundary } from "../components/error-boundary";
import { ToastProvider } from "../components/ui/toast";
import { TooltipProvider } from "../components/ui/tooltip";
import { LandingPage } from "../features/marketing/landing-page";
import { PricingPage } from "../features/marketing/pricing-page";
import { PrivacyPage } from "../features/marketing/privacy-page";
import { ApiProvider } from "../lib/api/api-provider";
import type { ApiClient } from "../lib/api/client";
import type { AuthSession } from "../lib/auth/auth-context";
import { AuthProvider } from "../lib/auth/clerk-auth-provider";
import { DASHBOARD_CONTENT } from "../lib/content/strings";
import { ThemeProvider } from "../lib/theme/theme-provider";
import { AppShell } from "./app-shell";
import { SignInPage, SignUpPage } from "./auth-pages";
import { ProtectedRoute } from "./protected-route";

function PlaceholderBoards() {
  return (
    <section className="mx-auto max-w-[1280px] px-4 py-12 sm:px-6">
      <h1 className="type-h1 text-ink">{DASHBOARD_CONTENT.title}</h1>
    </section>
  );
}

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
          <Route path="/boards" element={<PlaceholderBoards />} />
        </Route>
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
