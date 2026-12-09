import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { MemoryRouter } from "react-router";
import { describe, expect, it, vi } from "vitest";
import { ToastProvider } from "../../components/ui/toast";
import { ApiContext } from "../../lib/api/api-context";
import type { ApiClient } from "../../lib/api/client";
import type {
  AuditLogListResponse,
  MeResponse,
  PlansResponse,
  Workspace,
  WorkspaceDetail,
} from "../../lib/api/types";
import type { AuthSession } from "../../lib/auth/auth-context";
import { AuthProvider } from "../../lib/auth/clerk-auth-provider";
import { PRICING_CONTENT, WORKSPACE_CONTENT } from "../../lib/content/strings";
import { PricingPage } from "../marketing/pricing-page";
import { WorkspacesPage } from "./workspaces-page";

const SIGNED_IN_SESSION: AuthSession = {
  isConfigured: false,
  isLoaded: true,
  isSignedIn: true,
  userId: "11111111-1111-7111-8111-111111111111",
  displayName: "Ada",
  avatarUrl: null,
  getToken: () => Promise.resolve("test-token"),
  signOut: () => Promise.resolve(undefined),
};

const WORKSPACE_SAMPLE: Workspace = {
  id: "22222222-2222-7222-8222-222222222222",
  name: "Acme Design",
  slug: "acme-design",
  ownerId: "11111111-1111-7111-8111-111111111111",
  plan: "free",
  myRole: "admin",
  memberCount: 1,
  createdAt: "2026-12-09T00:00:00Z",
  updatedAt: "2026-12-09T00:00:00Z",
};

const WORKSPACE_DETAIL: WorkspaceDetail = {
  ...WORKSPACE_SAMPLE,
  members: [
    {
      userId: "11111111-1111-7111-8111-111111111111",
      displayName: "Ada",
      avatarUrl: null,
      role: "admin",
      createdAt: "2026-12-09T00:00:00Z",
    },
  ],
};

const AUDIT_SAMPLE: AuditLogListResponse = {
  items: [
    {
      id: 1,
      actorId: "11111111-1111-7111-8111-111111111111",
      actorDisplayName: "Ada",
      workspaceId: WORKSPACE_SAMPLE.id,
      boardId: null,
      action: "workspace.created",
      metadata: { slug: "acme-design" },
      createdAt: "2026-12-09T00:00:00Z",
    },
  ],
  nextCursor: null,
};

const FREE_LIMITS = {
  tier: "free" as const,
  maxBoards: 3,
  maxCollaboratorsPerBoard: 3,
  maxObjectsPerBoard: 2000,
  maxDocBytes: 2 * 1024 * 1024,
  exportFormats: ["png" as const, "svg" as const],
  versionHistoryDays: null,
  workspacesEnabled: false,
  configurable: false,
};

const PLANS_SAMPLE: PlansResponse = {
  plans: [
    FREE_LIMITS,
    {
      tier: "pro",
      maxBoards: null,
      maxCollaboratorsPerBoard: 25,
      maxObjectsPerBoard: 20000,
      maxDocBytes: 16 * 1024 * 1024,
      exportFormats: ["png", "svg", "pdf"],
      versionHistoryDays: null,
      workspacesEnabled: false,
      configurable: false,
    },
  ],
};

const ME_SAMPLE: MeResponse = {
  id: "11111111-1111-7111-8111-111111111111",
  displayName: "Ada",
  avatarUrl: null,
  plan: "free",
  boardCount: 1,
  limits: FREE_LIMITS,
};

function renderWithProviders(ui: React.ReactNode, api: Partial<ApiClient>) {
  const queryClient = new QueryClient({
    defaultOptions: { queries: { retry: false } },
  });
  return render(
    <MemoryRouter>
      <QueryClientProvider client={queryClient}>
        <AuthProvider sessionOverride={SIGNED_IN_SESSION}>
          <ApiContext.Provider value={api as ApiClient}>
            <ToastProvider>{ui}</ToastProvider>
          </ApiContext.Provider>
        </AuthProvider>
      </QueryClientProvider>
    </MemoryRouter>,
  );
}

describe("WorkspacesPage and Billing flows", () => {
  it("renders workspace members, audit log, and triggers team checkout", async () => {
    const createCheckoutSession = vi.fn(() =>
      Promise.resolve({ url: "https://checkout.stripe.test/ws" }),
    );
    const assignMock = vi.fn();
    Object.defineProperty(window, "location", {
      value: { assign: assignMock },
      writable: true,
    });

    renderWithProviders(<WorkspacesPage />, {
      listWorkspaces: vi.fn(() => Promise.resolve([WORKSPACE_SAMPLE])),
      getWorkspace: vi.fn(() => Promise.resolve(WORKSPACE_DETAIL)),
      listAuditLog: vi.fn(() => Promise.resolve(AUDIT_SAMPLE)),
      createCheckoutSession,
    });

    await waitFor(() => {
      expect(screen.getByText("workspace.created")).toBeInTheDocument();
    });

    const user = userEvent.setup();
    await user.click(screen.getByRole("button", { name: WORKSPACE_CONTENT.upgradeTeamButton }));

    await waitFor(() => {
      expect(createCheckoutSession).toHaveBeenCalledWith({
        plan: "team",
        subject: { type: "workspace", id: WORKSPACE_SAMPLE.id },
      });
      expect(assignMock).toHaveBeenCalledWith("https://checkout.stripe.test/ws");
    });
  });

  it("triggers Pro checkout from PricingPage when signed in", async () => {
    const createCheckoutSession = vi.fn(() =>
      Promise.resolve({ url: "https://checkout.stripe.test/pro" }),
    );
    const assignMock = vi.fn();
    Object.defineProperty(window, "location", {
      value: { assign: assignMock },
      writable: true,
    });

    renderWithProviders(<PricingPage />, {
      getPlans: vi.fn(() => Promise.resolve(PLANS_SAMPLE)),
      getMe: vi.fn(() => Promise.resolve(ME_SAMPLE)),
      listWorkspaces: vi.fn(() => Promise.resolve([])),
      createCheckoutSession,
    });

    const upgradeBtn = await screen.findByRole("button", { name: PRICING_CONTENT.tiers.pro.cta });
    const user = userEvent.setup();
    await user.click(upgradeBtn);

    await waitFor(() => {
      expect(createCheckoutSession).toHaveBeenCalledWith({
        plan: "pro",
        subject: { type: "user", id: ME_SAMPLE.id },
      });
      expect(assignMock).toHaveBeenCalledWith("https://checkout.stripe.test/pro");
    });
  });
});
