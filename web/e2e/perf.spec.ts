import { expect, test, type Page } from "@playwright/test";

declare const Buffer: { from(data: readonly number[]): Uint8Array };

const SAMPLE_USER_ID = "01930000-0000-7000-8000-000000000001";
const SAMPLE_BOARD_ID = "01930000-0000-7000-8000-000000000020";

function buildSignedInClerkScript(): string {
  return `(() => {
    const listeners = new Set();
    const statusListeners = new Set();
    const session = {
      id: "sess_perf_1",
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
      addListener(cb) { listeners.add(cb); return () => listeners.delete(cb); },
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
      buildUrlWithAuth: (to) => to || "/",
      __internal_getCachedResources: () => resources
    };
  })();`;
}

async function setupPerfSession(page: Page): Promise<void> {
  await page.route("https://*.clerk.accounts.dev/**", async (route) => {
    await route.fulfill({
      status: 200,
      headers: { "Access-Control-Allow-Origin": "*" },
      contentType: "application/javascript; charset=utf-8",
      body: buildSignedInClerkScript(),
    });
  });

  await page.route("**/api/v1/**", async (route) => {
    const request = route.request();
    const url = new URL(request.url());

    if (request.method() === "GET" && url.pathname === "/api/v1/me") {
      await route.fulfill({
        status: 200,
        contentType: "application/json",
        body: JSON.stringify({
          id: SAMPLE_USER_ID,
          displayName: "Ada Lovelace",
          avatarUrl: null,
          plan: "team",
          boardCount: 1,
          limits: {
            tier: "team",
            maxBoards: null,
            maxCollaboratorsPerBoard: null,
            maxObjectsPerBoard: null,
            maxDocBytes: 33_554_432,
            exportFormats: ["png", "svg", "pdf"],
            versionHistoryDays: 30,
            workspacesEnabled: true,
            configurable: false,
          },
        }),
      });
      return;
    }

    if (request.method() === "GET" && url.pathname === `/api/v1/boards/${SAMPLE_BOARD_ID}`) {
      await route.fulfill({
        status: 200,
        contentType: "application/json",
        body: JSON.stringify({
          id: SAMPLE_BOARD_ID,
          title: "Perf 20k board",
          visibility: "private",
          ownerId: SAMPLE_USER_ID,
          workspaceId: null,
          myRole: "owner",
          objectCount: 0,
          updatedAt: new Date().toISOString(),
          createdAt: new Date().toISOString(),
        }),
      });
      return;
    }

    if (
      request.method() === "POST" &&
      url.pathname === `/api/v1/boards/${SAMPLE_BOARD_ID}/ws-ticket`
    ) {
      await route.fulfill({
        status: 200,
        contentType: "application/json",
        body: JSON.stringify({
          ticket: "e2e-perf-ticket",
          expiresAt: new Date(Date.now() + 30_000).toISOString(),
          wsUrl: `ws://127.0.0.1:4173/ws/boards/${SAMPLE_BOARD_ID}?ticket=e2e-perf-ticket`,
        }),
      });
      return;
    }

    await route.fulfill({ status: 404, body: "{}" });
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

async function measurePanZoomFps(page: Page, frameCount: number): Promise<number> {
  return page.evaluate(async (totalFrames: number) => {
    const canvas = document.querySelector<HTMLCanvasElement>(
      'canvas[aria-label="Interactive whiteboard canvas"]',
    );
    if (canvas === null) {
      throw new Error("Canvas element not found");
    }
    const rect = canvas.getBoundingClientRect();
    const cx = rect.left + rect.width / 2;
    const cy = rect.top + rect.height / 2;

    return new Promise<number>((resolve) => {
      let count = 0;
      let startTime = 0;

      const step = (now: number) => {
        if (count === 0) {
          startTime = now;
        }
        count += 1;

        const isZoom = count % 15 === 0;
        const ev = new WheelEvent("wheel", {
          bubbles: true,
          cancelable: true,
          clientX: cx,
          clientY: cy,
          deltaX: isZoom ? 0 : 12,
          deltaY: isZoom ? (count % 30 === 0 ? 15 : -15) : 8,
          ctrlKey: isZoom,
        });
        canvas.dispatchEvent(ev);

        if (count >= totalFrames) {
          const elapsedSec = (now - startTime) / 1000;
          resolve(elapsedSec > 0 ? (count - 1) / elapsedSec : 0);
          return;
        }
        requestAnimationFrame(step);
      };

      requestAnimationFrame(step);
    });
  }, frameCount);
}

test.describe("Large-canvas performance (Phase 15)", () => {
  test("maintains >= 55 fps pan/zoom with 20,000 mixed objects and viewport culling", async ({
    page,
  }) => {
    await setupPerfSession(page);
    await page.goto(`/b/${SAMPLE_BOARD_ID}?perf=1`);

    const canvas = page.getByLabel("Interactive whiteboard canvas");
    await expect(canvas).toBeVisible();
    await expect(page.getByTestId("dev-perf-overlay")).toBeVisible();

    // 1. Baseline FPS on empty canvas
    const baselineFps = await measurePanZoomFps(page, 45);
    expect(baselineFps).toBeGreaterThanOrEqual(55);

    // 2. Seed 20,000 mixed objects and wait for spatial index + first render
    await page.getByTestId("perf-seed-20k").click();
    await expect(page.getByTestId("perf-visible")).toContainText("/20000", { timeout: 15_000 });

    const visibleText = await page.getByTestId("perf-visible").textContent();
    const match = visibleText?.match(/(\d+)\/20000/);
    const visibleCount = match?.[1] !== undefined ? Number(match[1]) : 20000;
    expect(visibleCount).toBeGreaterThan(0);
    expect(visibleCount).toBeLessThan(2000);

    // 3. Measure 60 pan/zoom frames at 20,000 objects
    const fps20k = await measurePanZoomFps(page, 60);
    const frameMsText = await page.getByTestId("perf-frame-ms").textContent();
    const frameMsMatch = frameMsText?.match(/([\d.]+)ms/);
    const frameMs = frameMsMatch?.[1] !== undefined ? Number(frameMsMatch[1]) : 999;

    // Record measured numbers in test output for TRACK.md
    console.log(
      `[perf-20k] baselineFps=${baselineFps.toFixed(1)}, fps20k=${fps20k.toFixed(1)}, frameMs=${frameMs.toFixed(2)}, visible=${String(visibleCount)}/20000`,
    );

    expect(fps20k).toBeGreaterThanOrEqual(55);
    expect(fps20k).toBeGreaterThanOrEqual(baselineFps * 0.65);
    expect(frameMs).toBeLessThan(16);
  });
});
