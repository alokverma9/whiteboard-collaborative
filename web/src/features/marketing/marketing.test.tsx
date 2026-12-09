import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import axe from "axe-core";
import { MemoryRouter } from "react-router";
import { describe, expect, it, vi } from "vitest";
import { ApiContext } from "../../lib/api/api-context";
import { ApiError, type ApiClient } from "../../lib/api/client";
import type { PlansResponse } from "../../lib/api/types";
import type { AuthSession } from "../../lib/auth/auth-context";
import { AuthProvider } from "../../lib/auth/clerk-auth-provider";
import {
  ERROR_CONTENT,
  LANDING_CONTENT,
  NAV_CONTENT,
  PRICING_CONTENT,
} from "../../lib/content/strings";
import { LandingPage } from "./landing-page";
import { PricingPage } from "./pricing-page";

const SIGNED_OUT_SESSION: AuthSession = {
  isConfigured: false,
  isLoaded: true,
  isSignedIn: false,
  userId: null,
  displayName: null,
  avatarUrl: null,
  getToken: () => Promise.resolve(null),
  signOut: () => Promise.resolve(undefined),
};

const SAMPLE_PLANS: PlansResponse = {
  plans: [
    {
      tier: "free",
      maxBoards: 3,
      maxCollaboratorsPerBoard: 3,
      maxObjectsPerBoard: 2000,
      maxDocBytes: 2 * 1024 * 1024,
      exportFormats: ["png", "svg"],
      versionHistoryDays: null,
      workspacesEnabled: false,
      configurable: false,
    },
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
    {
      tier: "team",
      maxBoards: null,
      maxCollaboratorsPerBoard: 50,
      maxObjectsPerBoard: 50000,
      maxDocBytes: 32 * 1024 * 1024,
      exportFormats: ["png", "svg", "pdf"],
      versionHistoryDays: 30,
      workspacesEnabled: true,
      configurable: false,
    },
    {
      tier: "enterprise",
      maxBoards: null,
      maxCollaboratorsPerBoard: null,
      maxObjectsPerBoard: null,
      maxDocBytes: 32 * 1024 * 1024,
      exportFormats: ["png", "svg", "pdf"],
      versionHistoryDays: null,
      workspacesEnabled: true,
      configurable: true,
    },
  ],
};

function makeMockApi(overrides: Partial<ApiClient> = {}): ApiClient {
  return {
    getPlans: () => Promise.resolve(SAMPLE_PLANS),
    getMe: () => Promise.reject(new Error("unused")),
    listBoards: () => Promise.reject(new Error("unused")),
    getBoard: () => Promise.reject(new Error("unused")),
    createBoard: () => Promise.reject(new Error("unused")),
    renameBoard: () => Promise.reject(new Error("unused")),
    deleteBoard: () => Promise.reject(new Error("unused")),
    listMembers: () => Promise.reject(new Error("unused")),
    updateMemberRole: () => Promise.reject(new Error("unused")),
    removeMember: () => Promise.reject(new Error("unused")),
    listShareLinks: () => Promise.reject(new Error("unused")),
    createShareLink: () => Promise.reject(new Error("unused")),
    revokeShareLink: () => Promise.reject(new Error("unused")),
    redeemShareLink: () => Promise.reject(new Error("unused")),
    createWsTicket: () => Promise.reject(new Error("unused")),
    listVersions: () => Promise.resolve([]),
    createVersion: () => Promise.reject(new Error("unused")),
    getVersionSnapshot: () => Promise.reject(new Error("unused")),
    restoreVersion: () => Promise.reject(new Error("unused")),
    exportBoard: () => Promise.reject(new Error("unused")),
    listWorkspaces: () => Promise.reject(new Error("unused")),
    createWorkspace: () => Promise.reject(new Error("unused")),
    getWorkspace: () => Promise.reject(new Error("unused")),
    putWorkspaceMember: () => Promise.reject(new Error("unused")),
    deleteWorkspaceMember: () => Promise.reject(new Error("unused")),
    listAuditLog: () => Promise.reject(new Error("unused")),
    createCheckoutSession: () => Promise.reject(new Error("unused")),
    createPortalSession: () => Promise.reject(new Error("unused")),
    ...overrides,
  };
}

describe("LandingPage & PricingPage", () => {
  it("renders landing hero, all 7 features, closing CTA, footer, and passes axe", async () => {
    const { container } = render(
      <AuthProvider sessionOverride={SIGNED_OUT_SESSION}>
        <MemoryRouter>
          <LandingPage />
        </MemoryRouter>
      </AuthProvider>,
    );

    expect(screen.getByRole("heading", { name: LANDING_CONTENT.heroH1 })).toBeInTheDocument();
    for (const feature of LANDING_CONTENT.features) {
      expect(screen.getByRole("heading", { name: feature.title })).toBeInTheDocument();
    }
    expect(screen.getByText(LANDING_CONTENT.closingCta)).toBeInTheDocument();
    expect(screen.getByText(LANDING_CONTENT.footerText)).toBeInTheDocument();

    const results = await axe.run(container, {
      rules: { "color-contrast": { enabled: false }, region: { enabled: false } },
    });
    expect(results.violations).toEqual([]);
  });

  it("renders loading skeleton, error retry, and all 4 tiers from /api/v1/plans", async () => {
    const user = userEvent.setup();
    const getPlans = vi
      .fn<ApiClient["getPlans"]>()
      .mockRejectedValueOnce(
        new ApiError({
          status: 503,
          code: "busy",
          detail: "Unavailable",
          requestId: "req-plan-1",
        }),
      )
      .mockResolvedValueOnce(SAMPLE_PLANS);

    const queryClient = new QueryClient({
      defaultOptions: { queries: { retry: false } },
    });

    const { container } = render(
      <AuthProvider sessionOverride={SIGNED_OUT_SESSION}>
        <QueryClientProvider client={queryClient}>
          <ApiContext.Provider value={makeMockApi({ getPlans })}>
            <MemoryRouter>
              <PricingPage />
            </MemoryRouter>
          </ApiContext.Provider>
        </QueryClientProvider>
      </AuthProvider>,
    );

    expect(screen.getByLabelText("Loading plans")).toHaveAttribute("aria-busy", "true");

    expect(await screen.findByRole("alert")).toHaveTextContent(ERROR_CONTENT.generic);
    await user.click(screen.getByRole("button", { name: ERROR_CONTENT.detailsToggle }));
    expect(screen.getByText(/req-plan-1/)).toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: NAV_CONTENT.retry }));

    await waitFor(() => {
      expect(
        screen.getByRole("heading", { name: PRICING_CONTENT.tiers.free.name }),
      ).toBeInTheDocument();
    });
    expect(
      screen.getByRole("heading", { name: PRICING_CONTENT.tiers.pro.name }),
    ).toBeInTheDocument();
    expect(
      screen.getByRole("heading", { name: PRICING_CONTENT.tiers.team.name }),
    ).toBeInTheDocument();
    expect(
      screen.getByRole("heading", { name: PRICING_CONTENT.tiers.enterprise.name }),
    ).toBeInTheDocument();
    expect(screen.getByText("3 boards")).toBeInTheDocument();
    expect(screen.getByText("30-day version history")).toBeInTheDocument();
    expect(screen.getByText(PRICING_CONTENT.note)).toBeInTheDocument();

    const results = await axe.run(container, {
      rules: { "color-contrast": { enabled: false }, region: { enabled: false } },
    });
    expect(results.violations).toEqual([]);
  });
});
