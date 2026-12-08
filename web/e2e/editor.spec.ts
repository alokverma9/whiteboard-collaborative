import AxeBuilder from "@axe-core/playwright";
import { expect, test, type Page, type Route } from "@playwright/test";

const SAMPLE_USER_ID = "01930000-0000-7000-8000-000000000001";
const SAMPLE_BOARD_ID = "01930000-0000-7000-8000-000000000010";

function buildSignedInClerkScript(): string {
  return `(() => {
    const listeners = new Set();
    const statusListeners = new Set();
    const session = {
      id: "sess_e2e_1",
      status: "active",
      actor: null,
      factorVerificationAge: null,
      lastActiveToken: { jwt: { claims: {} } },
      getToken: async () => "e2e-mock-jwt"
    };
    const user = {
      id: "${SAMPLE_USER_ID}",
      fullName: "Ada Lovelace",
      username: "ada",
      firstName: "Ada",
      imageUrl: null,
      organizationMemberships: []
    };
    const client = { sessions: [session], signIn: {}, signUp: {} };
    const resources = { client, session, user, organization: null };
    const noop = () => {};
    const empty = () => "";
    window.__internal_ClerkUICtor = function MockClerkUI() {};
    window.Clerk = {
      loaded: false,
      status: undefined,
      version: "5.0.0-e2e",
      uiVersion: "1.0.0-e2e",
      isSignedIn: true,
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
          if (!opts || !opts.skipInitialEmit) cb("ready");
        }
        return () => statusListeners.delete(cb);
      },
      off: noop,
      signOut: async () => undefined,
      redirectToSignIn: noop,
      redirectToSignUp: noop,
      openSignIn: noop,
      openSignUp: noop,
      mountSignIn: noop,
      unmountSignIn: noop,
      mountSignUp: noop,
      unmountSignUp: noop,
      mountUserButton: noop,
      unmountUserButton: noop,
      mountUserProfile: noop,
      unmountUserProfile: noop,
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

async function setupEditorSession(page: Page): Promise<string[]> {
  const apiRequests: string[] = [];

  await page.route("https://*.clerk.accounts.dev/**", async (route: Route) => {
    await route.fulfill({
      status: 200,
      headers: { "Access-Control-Allow-Origin": "*" },
      contentType: "application/javascript; charset=utf-8",
      body: buildSignedInClerkScript(),
    });
  });

  await page.route("**/api/**", async (route: Route) => {
    apiRequests.push(route.request().url());
    await route.abort();
  });

  return apiRequests;
}

test.describe("Board canvas editor (Phase 07)", () => {
  test("supports draw -> select -> move -> delete, shortcuts, view-only toggle, and passes axe", async ({
    page,
  }) => {
    const errors: string[] = [];
    page.on("pageerror", (err) => errors.push(err.message));
    page.on("console", (msg) => {
      if (msg.type() === "error") errors.push(msg.text());
    });

    const apiRequests = await setupEditorSession(page);

    await page.goto(`/b/${SAMPLE_BOARD_ID}`);
    const canvas = page.getByLabel("Interactive whiteboard canvas");
    await expect(canvas).toBeVisible();
    await expect(
      page.getByText("Pick a tool and start drawing. Press ? for shortcuts."),
    ).toBeVisible();

    const box = await canvas.boundingBox();
    expect(box).not.toBeNull();
    if (box === null) return;

    const cx = box.x + box.width / 2;
    const cy = box.y + box.height / 2;

    // 1. Draw a rectangle using keyboard shortcut R
    await page.keyboard.press("r");
    await expect(page.getByRole("button", { name: "Rectangle (R)" })).toHaveAttribute(
      "aria-pressed",
      "true",
    );

    await page.mouse.move(cx - 80, cy - 50);
    await page.mouse.down();
    await page.mouse.move(cx + 80, cy + 50, { steps: 5 });
    await page.mouse.up();

    // Empty hint vanishes once an object exists
    await expect(
      page.getByText("Pick a tool and start drawing. Press ? for shortcuts."),
    ).toBeHidden();

    // 2. Select the rectangle with V and click its top edge (away from resize handles)
    await page.keyboard.press("v");
    await page.mouse.click(cx - 40, cy - 50);
    await expect(page.getByRole("button", { name: "Delete (Del)" })).toBeVisible();

    // 3. Move the rectangle (+120, +90)
    await page.mouse.move(cx - 40, cy - 50);
    await page.mouse.down();
    await page.mouse.move(cx + 80, cy + 40, { steps: 6 });
    await page.mouse.up();

    // Click empty space at old position -> deselects
    await page.mouse.click(cx - 40, cy - 50);
    await expect(page.getByRole("button", { name: "Delete (Del)" })).toBeHidden();

    // Click new top edge at (cx + 80, cy + 40) -> reselects!
    await page.mouse.click(cx + 80, cy + 40);
    await expect(page.getByRole("button", { name: "Delete (Del)" })).toBeVisible();

    // 4. Delete via keyboard Delete key
    await page.keyboard.press("Delete");
    await expect(page.getByRole("button", { name: "Delete (Del)" })).toBeHidden();
    await expect(
      page.getByText("Pick a tool and start drawing. Press ? for shortcuts."),
    ).toBeVisible();

    // 5. Undo restores it, then draw a pen stroke too
    await page.keyboard.press("ControlOrMeta+z");
    await expect(
      page.getByText("Pick a tool and start drawing. Press ? for shortcuts."),
    ).toBeHidden();

    await page.keyboard.press("p");
    await page.mouse.move(cx - 120, cy + 80);
    await page.mouse.down();
    await page.mouse.move(cx - 60, cy + 110, { steps: 4 });
    await page.mouse.move(cx - 20, cy + 90, { steps: 4 });
    await page.mouse.up();

    // 6. Shortcuts dialog (?) and zoom shortcuts (+ / 0)
    await page.keyboard.press("=");
    await expect(page.getByRole("button", { name: "Reset zoom to 100% (0)" })).toHaveText("125%");
    await page.keyboard.press("0");
    await expect(page.getByRole("button", { name: "Reset zoom to 100% (0)" })).toHaveText("100%");

    await page.keyboard.press("?");
    await expect(page.getByRole("dialog", { name: "Keyboard shortcuts" })).toBeVisible();
    await page.keyboard.press("Escape");
    await expect(page.getByRole("dialog", { name: "Keyboard shortcuts" })).toBeHidden();

    // 7. View-only mode toggle
    await page.getByRole("button", { name: "View-only preview" }).click();
    await expect(page.getByText("You have view-only access to this board.")).toBeVisible();
    await expect(page.getByRole("button", { name: "Pen (P)" })).toBeHidden();

    // 8. Axe checks in both themes
    const initialAxe = await new AxeBuilder({ page }).analyze();
    expect(initialAxe.violations).toEqual([]);

    await page.getByRole("button", { name: /^Switch to (light|dark) theme$/ }).click();
    const toggledAxe = await new AxeBuilder({ page }).analyze();
    expect(toggledAxe.violations).toEqual([]);

    // Local-only phase: zero network calls made by editor
    expect(apiRequests).toEqual([]);
    expect(errors).toEqual([]);
  });
});
