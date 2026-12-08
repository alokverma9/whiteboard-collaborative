import AxeBuilder from "@axe-core/playwright";
import { expect, test, type Page, type Route } from "@playwright/test";

declare const Buffer: { from(data: readonly number[]): Uint8Array };

interface MockSessionOptions {
  signedIn: boolean;
}

const SAMPLE_PLANS = {
  plans: [
    {
      tier: "free",
      maxBoards: 3,
      maxCollaboratorsPerBoard: 3,
      maxObjectsPerBoard: 2000,
      maxDocBytes: 2097152,
      exportFormats: ["png", "svg"],
      versionHistoryDays: null,
      workspacesEnabled: false,
      configurable: false,
    },
    {
      tier: "pro",
      maxBoards: null,
      maxCollaboratorsPerBoard: 10,
      maxObjectsPerBoard: 15000,
      maxDocBytes: 10485760,
      exportFormats: ["png", "svg", "pdf"],
      versionHistoryDays: 30,
      workspacesEnabled: false,
      configurable: false,
    },
    {
      tier: "team",
      maxBoards: null,
      maxCollaboratorsPerBoard: 50,
      maxObjectsPerBoard: 50000,
      maxDocBytes: 52428800,
      exportFormats: ["png", "svg", "pdf"],
      versionHistoryDays: 90,
      workspacesEnabled: true,
      configurable: false,
    },
    {
      tier: "enterprise",
      maxBoards: null,
      maxCollaboratorsPerBoard: null,
      maxObjectsPerBoard: null,
      maxDocBytes: 52428800,
      exportFormats: ["png", "svg", "pdf"],
      versionHistoryDays: null,
      workspacesEnabled: true,
      configurable: true,
    },
  ],
};

const SAMPLE_USER_ID = "01930000-0000-7000-8000-000000000001";
const SAMPLE_BOARD_ID = "01930000-0000-7000-8000-000000000010";

function buildMockClerkScript(signedIn: boolean): string {
  const sessionBlock = signedIn
    ? `{
        id: "sess_e2e_1",
        status: "active",
        actor: null,
        factorVerificationAge: null,
        lastActiveToken: { jwt: { claims: {} } },
        getToken: async () => "e2e-mock-jwt"
      }`
    : "null";

  const userBlock = signedIn
    ? `{
        id: "${SAMPLE_USER_ID}",
        fullName: "Ada Lovelace",
        username: "ada",
        firstName: "Ada",
        imageUrl: null,
        organizationMemberships: []
      }`
    : "null";

  return `(() => {
    const listeners = new Set();
    const statusListeners = new Set();
    const session = ${sessionBlock};
    const user = ${userBlock};
    const client = { sessions: session ? [session] : [], signIn: {}, signUp: {} };
    const resources = { client, session, user, organization: null };
    const noop = () => {};
    const empty = () => "";
    window.__internal_ClerkUICtor = function MockClerkUI() {};
    window.Clerk = {
      loaded: false,
      status: undefined,
      version: "5.0.0-e2e",
      uiVersion: "1.0.0-e2e",
      isSignedIn: Boolean(session),
      client,
      session,
      user,
      organization: null,
      telemetry: { record: noop, recordOnce: noop },
      __internal_lastEmittedResources: resources,
      async load() {
        window.Clerk.loaded = true;
        window.Clerk.status = "ready";
        for (const cb of listeners) cb(resources);
        for (const cb of statusListeners) cb("ready");
      },
      addListener(cb, opts) {
        listeners.add(cb);
        if (!opts || !opts.skipInitialEmit) {
          cb(resources);
        }
        return () => listeners.delete(cb);
      },
      on(event, cb, opts) {
        if (event === "status") {
          statusListeners.add(cb);
          if (opts && opts.notify && window.Clerk.status) {
            cb(window.Clerk.status);
          }
        }
        return () => statusListeners.delete(cb);
      },
      off(event, cb) {
        if (event === "status") {
          statusListeners.delete(cb);
        }
      },
      setActive: async () => {},
      signOut: async () => {
        window.Clerk.session = null;
        window.Clerk.user = null;
        window.Clerk.isSignedIn = false;
        window.Clerk.__internal_lastEmittedResources = {
          client: { sessions: [], signIn: {}, signUp: {} },
          session: null,
          user: null,
          organization: null
        };
        for (const cb of listeners) cb(window.Clerk.__internal_lastEmittedResources);
      },
      mountUserButton(node) {
        if (!node) return;
        const btn = document.createElement("button");
        btn.type = "button";
        btn.setAttribute("aria-label", "AL account menu");
        btn.textContent = "AL";
        btn.style.cssText =
          "height:2rem;width:2rem;border-radius:9999px;border:1px solid var(--hairline);background:var(--surface-2);color:var(--ink);font-size:0.75rem;font-weight:600;";
        node.replaceChildren(btn);
      },
      unmountUserButton(node) {
        if (node) node.replaceChildren();
      },
      mountSignIn(node) {
        if (!node) return;
        const box = document.createElement("div");
        box.setAttribute("role", "region");
        box.setAttribute("aria-label", "Sign in form");
        box.textContent = "Sign in form";
        node.replaceChildren(box);
      },
      unmountSignIn(node) {
        if (node) node.replaceChildren();
      },
      mountSignUp(node) {
        if (!node) return;
        const box = document.createElement("div");
        box.setAttribute("role", "region");
        box.setAttribute("aria-label", "Sign up form");
        box.textContent = "Sign up form";
        node.replaceChildren(box);
      },
      unmountSignUp(node) {
        if (node) node.replaceChildren();
      },
      buildSignInUrl: () => "/sign-in",
      buildSignUpUrl: () => "/sign-up",
      buildAfterSignInUrl: () => "/boards",
      buildAfterSignUpUrl: () => "/boards",
      buildAfterSignOutUrl: () => "/",
      buildUserProfileUrl: empty,
      buildHomeUrl: () => "/",
      buildCreateOrganizationUrl: empty,
      buildOrganizationProfileUrl: empty,
      buildWaitlistUrl: empty,
      buildTasksUrl: empty,
      buildUrlWithAuth: (to) => to || "/"
    };
  })();`;
}

async function setupRoutes(page: Page, options: MockSessionOptions) {
  let boards = [
    {
      id: SAMPLE_BOARD_ID,
      title: "Architecture sketch",
      visibility: "private",
      ownerId: SAMPLE_USER_ID,
      workspaceId: null,
      myRole: "owner",
      objectCount: 4,
      updatedAt: new Date(Date.now() - 120_000).toISOString(),
      createdAt: new Date(Date.now() - 3_600_000).toISOString(),
    },
    {
      id: "01930000-0000-7000-8000-000000000011",
      title: "Design review",
      visibility: "private",
      ownerId: "01930000-0000-7000-8000-000000000002",
      workspaceId: null,
      myRole: "viewer",
      objectCount: 12,
      updatedAt: new Date(Date.now() - 3_600_000).toISOString(),
      createdAt: new Date(Date.now() - 7_200_000).toISOString(),
    },
  ];

  await page.route("https://*.clerk.accounts.dev/**", async (route: Route) => {
    await route.fulfill({
      status: 200,
      headers: { "Access-Control-Allow-Origin": "*" },
      contentType: "application/javascript; charset=utf-8",
      body: buildMockClerkScript(options.signedIn),
    });
  });

  await page.route("**/api/v1/plans", async (route: Route) => {
    await route.fulfill({
      status: 200,
      contentType: "application/json",
      body: JSON.stringify(SAMPLE_PLANS),
    });
  });

  await page.route("**/api/v1/me", async (route: Route) => {
    await route.fulfill({
      status: 200,
      contentType: "application/json",
      body: JSON.stringify({
        id: SAMPLE_USER_ID,
        displayName: "Ada Lovelace",
        avatarUrl: null,
        plan: "free",
        boardCount: boards.filter((b) => b.ownerId === SAMPLE_USER_ID).length,
        limits: SAMPLE_PLANS.plans[0],
      }),
    });
  });

  await page.route("**/api/v1/boards**", async (route: Route) => {
    const request = route.request();
    const url = new URL(request.url());
    const pathname = url.pathname;

    if (request.method() === "GET" && pathname === "/api/v1/boards") {
      const scope = url.searchParams.get("scope") ?? "all";
      const filtered = boards.filter((b) => {
        if (scope === "owned") return b.ownerId === SAMPLE_USER_ID;
        if (scope === "shared") return b.ownerId !== SAMPLE_USER_ID;
        return true;
      });
      await route.fulfill({
        status: 200,
        contentType: "application/json",
        body: JSON.stringify({ items: filtered, nextCursor: null }),
      });
      return;
    }

    if (request.method() === "POST" && pathname === "/api/v1/boards") {
      const payload = request.postDataJSON() as { title: string };
      const created = {
        id: "01930000-0000-7000-8000-000000000099",
        title: payload.title,
        visibility: "private",
        ownerId: SAMPLE_USER_ID,
        workspaceId: null,
        myRole: "owner",
        objectCount: 0,
        updatedAt: new Date().toISOString(),
        createdAt: new Date().toISOString(),
      };
      boards = [created, ...boards];
      await route.fulfill({
        status: 201,
        contentType: "application/json",
        body: JSON.stringify(created),
      });
      return;
    }

    const match = /^\/api\/v1\/boards\/([^/]+)$/.exec(pathname);
    if (match !== null) {
      const id = match[1];
      if (request.method() === "GET") {
        const existing = boards.find((b) => b.id === id);
        if (existing === undefined) {
          await route.fulfill({ status: 404, body: "{}" });
          return;
        }
        await route.fulfill({
          status: 200,
          contentType: "application/json",
          body: JSON.stringify(existing),
        });
        return;
      }

      if (request.method() === "PATCH") {
        const payload = request.postDataJSON() as { title: string };
        const existing = boards.find((b) => b.id === id);
        if (existing === undefined) {
          await route.fulfill({ status: 404, body: "{}" });
          return;
        }
        const updated = { ...existing, title: payload.title, updatedAt: new Date().toISOString() };
        boards = boards.map((b) => (b.id === id ? updated : b));
        await route.fulfill({
          status: 200,
          contentType: "application/json",
          body: JSON.stringify(updated),
        });
        return;
      }

      if (request.method() === "DELETE") {
        boards = boards.filter((b) => b.id !== id);
        await route.fulfill({ status: 204, body: "" });
        return;
      }
    }

    if (request.method() === "POST" && /^\/api\/v1\/boards\/[^/]+\/ws-ticket$/.test(pathname)) {
      await route.fulfill({
        status: 200,
        contentType: "application/json",
        body: JSON.stringify({
          ticket: "smoke-ticket",
          expiresAt: new Date(Date.now() + 30_000).toISOString(),
          wsUrl: `ws://127.0.0.1:4173/ws/boards/${SAMPLE_BOARD_ID}?ticket=smoke-ticket`,
        }),
      });
      return;
    }

    await route.fallback();
  });

  await page.routeWebSocket(/\/ws\/boards\//, (ws) => {
    let handshaked = false;
    ws.onMessage(() => {
      if (!handshaked) {
        handshaked = true;
        ws.send(Buffer.from([0x00, 0x00]));
        ws.send(Buffer.from([0x01, 0x00, 0x00]));
      }
    });
  });
}

function attachRuntimeErrorCollector(page: Page): () => string[] {
  const errors: string[] = [];
  page.on("pageerror", (error) => {
    errors.push(`pageerror: ${error.message}`);
  });
  page.on("console", (message) => {
    if (message.type() === "error") {
      errors.push(`console.error: ${message.text()}`);
    }
  });
  return () => errors;
}

async function assertNoA11yViolations(page: Page, label: string) {
  const results = await new AxeBuilder({ page })
    .withTags(["wcag2a", "wcag2aa", "wcag21a", "wcag21aa", "wcag22aa"])
    .analyze();

  const violations = results.violations.map((v) => ({
    id: v.id,
    impact: v.impact,
    description: v.description,
    nodes: v.nodes.map((n) => n.html),
  }));

  expect(violations, `axe violations on ${label}: ${JSON.stringify(violations, null, 2)}`).toEqual(
    [],
  );
}

test.describe("Web app shell smoke & accessibility", () => {
  test.use({ colorScheme: "dark" });

  test("serves CSP meta tag and security headers with zero runtime errors", async ({ page }) => {
    const getErrors = attachRuntimeErrorCollector(page);
    await setupRoutes(page, { signedIn: false });

    const response = await page.goto("/");
    expect(response).not.toBeNull();
    const headers = response?.headers() ?? {};

    expect(headers["content-security-policy"]).toContain("default-src 'self'");
    expect(headers["content-security-policy"]).toContain("frame-ancestors 'none'");
    expect(headers["x-content-type-options"]).toBe("nosniff");
    expect(headers["x-frame-options"]).toBe("DENY");
    expect(headers["referrer-policy"]).toBe("no-referrer");
    expect(headers["permissions-policy"]).toContain("camera=()");
    expect(headers["cross-origin-opener-policy"]).toBe("same-origin");

    const cspMeta = await page
      .locator('meta[http-equiv="Content-Security-Policy"]')
      .getAttribute("content");
    expect(cspMeta).toContain("default-src 'self'");
    expect(cspMeta).not.toContain("frame-ancestors");

    await expect(
      page.getByRole("heading", { name: "A whiteboard that stays fast when everyone is on it." }),
    ).toBeVisible();
    expect(getErrors()).toEqual([]);
  });

  test("public routes (landing, pricing, privacy, 404, auth guard) pass axe in dark and light themes", async ({
    page,
  }) => {
    const getErrors = attachRuntimeErrorCollector(page);
    await setupRoutes(page, { signedIn: false });

    await page.goto("/");
    await expect(page.locator("html")).not.toHaveAttribute("data-theme", /./);
    await assertNoA11yViolations(page, "landing (dark)");

    await page.getByRole("button", { name: "Switch to light theme" }).click();
    await expect(page.locator("html")).toHaveAttribute("data-theme", "light");
    await assertNoA11yViolations(page, "landing (light)");

    await page.getByRole("link", { name: "Pricing" }).first().click();
    await expect(page.getByRole("heading", { name: "Pricing" })).toBeVisible();
    await expect(page.getByRole("heading", { name: "Pro" })).toBeVisible();
    await assertNoA11yViolations(page, "pricing (light)");

    await page.getByRole("button", { name: "Switch to dark theme" }).click();
    await expect(page.locator("html")).toHaveAttribute("data-theme", "dark");
    await assertNoA11yViolations(page, "pricing (dark)");

    await page.goto("/privacy");
    await expect(page.getByRole("heading", { name: "Privacy" })).toBeVisible();
    await assertNoA11yViolations(page, "privacy (dark)");

    await page.goto("/boards");
    await expect(page).toHaveURL(/\/sign-in/);
    await assertNoA11yViolations(page, "sign-in (dark)");

    await page.goto("/this-route-does-not-exist");
    await expect(page.getByRole("heading", { name: "Page not found" })).toBeVisible();
    await assertNoA11yViolations(page, "404 (dark)");

    expect(getErrors()).toEqual([]);
  });

  test("signed-in dashboard, dialogs, /b/:id editor, and keyboard flow pass axe", async ({
    page,
  }) => {
    const getErrors = attachRuntimeErrorCollector(page);
    await setupRoutes(page, { signedIn: true });

    await page.goto("/boards");
    await expect(page.getByRole("heading", { name: "Your boards" })).toBeVisible();
    await expect(page.getByText("Architecture sketch")).toBeVisible();

    // Keyboard-only check: skip link is the first focus stop on page load
    await page.keyboard.press("Tab");
    await expect(page.getByRole("link", { name: "Skip to content" })).toBeFocused();

    await assertNoA11yViolations(page, "dashboard (dark)");

    // Light theme dashboard check
    await page.getByRole("button", { name: "Switch to light theme" }).click();
    await expect(page.locator("html")).toHaveAttribute("data-theme", "light");
    await assertNoA11yViolations(page, "dashboard (light)");
    await page.getByRole("button", { name: "Switch to dark theme" }).click();

    // Open New board dialog via keyboard
    const newBoardBtn = page.getByRole("button", { name: "New board" });
    await newBoardBtn.focus();
    await page.keyboard.press("Enter");
    await expect(page.getByRole("dialog", { name: "New board" })).toBeVisible();
    await assertNoA11yViolations(page, "new board dialog");

    const titleInput = page.getByLabel("Board title");
    await titleInput.fill("Sprint planning");
    await page.keyboard.press("Enter");
    await expect(page.getByText("Board created.", { exact: true })).toBeVisible();
    await expect(page.getByText("Sprint planning")).toBeVisible();

    // Rename dialog a11y
    await page.getByRole("button", { name: "Rename board Architecture sketch" }).click();
    await expect(page.getByRole("dialog", { name: "Rename board" })).toBeVisible();
    await assertNoA11yViolations(page, "rename board dialog");
    await page.keyboard.press("Escape");
    await expect(page.getByRole("dialog", { name: "Rename board" })).toBeHidden();

    // Delete dialog a11y + undo toast
    await page.getByRole("button", { name: "Delete board Architecture sketch" }).click();
    await expect(page.getByRole("dialog", { name: 'Delete "Architecture sketch"?' })).toBeVisible();
    await assertNoA11yViolations(page, "delete board dialog");
    await page.getByRole("button", { name: "Delete board" }).click();
    await expect(page.getByText("Board deleted.", { exact: true })).toBeVisible();
    await page.getByRole("button", { name: "Undo" }).click();
    await expect(page.getByText("Board restored.", { exact: true })).toBeVisible();

    // /b/:id canvas editor route + invalid UUID 404
    await page.getByRole("link", { name: "Open board: Architecture sketch" }).click();
    await expect(page).toHaveURL(`/b/${SAMPLE_BOARD_ID}`);
    await expect(page.getByLabel("Interactive whiteboard canvas")).toBeVisible();
    await expect(page.getByRole("toolbar", { name: "Drawing tools" })).toBeVisible();
    await assertNoA11yViolations(page, "board editor (dark)");

    await page.goto("/b/not-a-valid-uuid");
    await expect(page.getByRole("heading", { name: "Page not found" })).toBeVisible();

    expect(getErrors()).toEqual([]);
  });
});
