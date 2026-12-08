import {
  expect,
  test,
  type Browser,
  type BrowserContext,
  type Page,
  type Route,
} from "@playwright/test";
import { startRealtimeTestHarness, type RealtimeTestHarness } from "./support/server-harness.mjs";

function buildClerkScript(user: {
  readonly id: string;
  readonly name: string;
  readonly jwt: string;
}): string {
  return `(() => {
    const listeners = new Set();
    const statusListeners = new Set();
    const session = {
      id: "sess_${user.id}",
      status: "active",
      actor: null,
      factorVerificationAge: null,
      lastActiveToken: { jwt: { claims: {} } },
      getToken: async () => "${user.jwt}"
    };
    const user = {
      id: "${user.id}",
      fullName: "${user.name}",
      username: "${user.name.toLowerCase()}",
      firstName: "${user.name}",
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
        if (!opts || !opts.skipInitialEmit) cb(resources);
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

async function openUserContext(
  browser: Browser,
  harness: RealtimeTestHarness,
  user: { readonly id: string; readonly name: string; readonly jwt: string },
): Promise<{ readonly context: BrowserContext; readonly page: Page }> {
  const context = await browser.newContext({ viewport: { width: 1280, height: 720 } });
  const page = await context.newPage();

  await page.route("https://*.clerk.accounts.dev/**", async (route: Route) => {
    await route.fulfill({
      status: 200,
      headers: { "Access-Control-Allow-Origin": "*" },
      contentType: "application/javascript; charset=utf-8",
      body: buildClerkScript(user),
    });
  });

  await page.route("http://127.0.0.1:4173/api/**", async (route: Route) => {
    const req = route.request();
    const targetUrl = req.url().replace("http://127.0.0.1:4173", harness.httpBaseUrl);
    try {
      const response = await route.fetch({ url: targetUrl });
      await route.fulfill({ response });
    } catch {
      await route.abort();
    }
  });

  return { context, page };
}

async function getCanvasSnapshot(page: Page): Promise<string> {
  return await page.evaluate(() => {
    const canvas = document.querySelector("canvas");
    return canvas instanceof HTMLCanvasElement ? canvas.toDataURL() : "";
  });
}

test.describe.serial("Two-user realtime collaboration (Phase 08)", () => {
  let harness: RealtimeTestHarness;
  let jwtA = "";
  let jwtB = "";
  let userAId = "";
  let userBId = "";

  test.beforeAll(async () => {
    harness = await startRealtimeTestHarness();
    const runId = String(Date.now());
    jwtA = harness.mintToken(`e2e_alice_${runId}`, "Alice");
    jwtB = harness.mintToken(`e2e_bob_${runId}`, "Bob");
    const userA = await harness.provisionUser(jwtA);
    const userB = await harness.provisionUser(jwtB);
    userAId = userA.id;
    userBId = userB.id;
  });

  test.afterAll(async () => {
    await harness.stop();
  });

  async function createSharedBoard(title: string): Promise<string> {
    const board = await harness.createBoard(jwtA, title);
    await harness.addBoardMember(jwtA, board.id, userBId, "editor");
    return board.id;
  }

  test("Scenario 1: two browsers draw, move, delete, and converge in real time", async ({
    browser,
  }) => {
    const boardId = await createSharedBoard("E2E Collab Draw Move Delete");
    const peerA = await openUserContext(browser, harness, {
      id: userAId,
      name: "Alice",
      jwt: jwtA,
    });
    const peerB = await openUserContext(browser, harness, { id: userBId, name: "Bob", jwt: jwtB });

    try {
      await Promise.all([peerA.page.goto(`/b/${boardId}`), peerB.page.goto(`/b/${boardId}`)]);
      await expect(peerA.page.getByTestId("connection-status-chip")).toHaveText("Connected");
      await expect(peerB.page.getByTestId("connection-status-chip")).toHaveText("Connected");

      const canvasA = peerA.page.getByLabel("Interactive whiteboard canvas");
      const box = await canvasA.boundingBox();
      expect(box).not.toBeNull();
      if (box === null) return;
      const cx = box.x + box.width / 2;
      const cy = box.y + box.height / 2;

      // 1. Alice draws a pen stroke -> Bob sees it quickly (live + committed)
      await peerA.page.keyboard.press("p");
      await peerA.page.mouse.move(cx - 140, cy - 90);
      await peerA.page.mouse.down();
      await peerA.page.mouse.move(cx - 80, cy - 60, { steps: 4 });
      await peerA.page.mouse.move(cx - 20, cy - 85, { steps: 4 });
      const strokeCommittedAt = Date.now();
      await peerA.page.mouse.up();

      await expect(
        peerB.page.getByText("Pick a tool and start drawing. Press ? for shortcuts."),
      ).toBeHidden({ timeout: 2000 });
      const syncLatencyMs = Date.now() - strokeCommittedAt;
      expect(syncLatencyMs).toBeLessThan(1000);

      // 2. Alice draws a rectangle; Bob selects & moves it (+90, +50)
      await peerA.page.keyboard.press("r");
      await peerA.page.mouse.move(cx - 60, cy - 40);
      await peerA.page.mouse.down();
      await peerA.page.mouse.move(cx + 60, cy + 40, { steps: 4 });
      await peerA.page.mouse.up();

      await peerB.page.keyboard.press("v");
      await expect(async () => {
        await peerB.page.mouse.click(cx - 30, cy - 40);
        await expect(peerB.page.getByRole("button", { name: "Delete (Del)" })).toBeVisible({
          timeout: 300,
        });
      }).toPass({ timeout: 3000 });

      // Drag away from resize handles (+90, +50)
      await peerB.page.mouse.move(cx - 30, cy - 40);
      await peerB.page.mouse.down();
      await peerB.page.mouse.move(cx + 60, cy + 10, { steps: 5 });
      await peerB.page.mouse.up();

      // 3. Alice verifies the moved rectangle is at the new coordinates and deletes it
      await peerA.page.keyboard.press("v");
      await expect(async () => {
        await peerA.page.mouse.click(cx + 60, cy + 10);
        await expect(peerA.page.getByRole("button", { name: "Delete (Del)" })).toBeVisible({
          timeout: 300,
        });
      }).toPass({ timeout: 3000 });

      await peerA.page.keyboard.press("Delete");
      await expect(peerA.page.getByRole("button", { name: "Delete (Del)" })).toBeHidden();

      // Bob clears selection and verifies the deleted rectangle is gone and canvases match
      await peerB.page.keyboard.press("Escape");
      await peerA.page.keyboard.press("Escape");

      await expect(async () => {
        await peerB.page.mouse.click(cx + 60, cy + 10);
        await expect(peerB.page.getByRole("button", { name: "Delete (Del)" })).toBeHidden({
          timeout: 300,
        });
      }).toPass({ timeout: 3000 });

      await expect(async () => {
        const snapA = await getCanvasSnapshot(peerA.page);
        const snapB = await getCanvasSnapshot(peerB.page);
        expect(snapA.length).toBeGreaterThan(100);
        expect(snapA).toBe(snapB);
      }).toPass({ timeout: 8000 });
    } finally {
      await peerA.context.close();
      await peerB.context.close();
      await harness.deleteBoard(jwtA, boardId).catch(() => undefined);
    }
  });

  test("Scenario 2: concurrent edits to the same shape converge identically on both browsers", async ({
    browser,
  }) => {
    const boardId = await createSharedBoard("E2E Collab Concurrent Edits");
    const peerA = await openUserContext(browser, harness, {
      id: userAId,
      name: "Alice",
      jwt: jwtA,
    });
    const peerB = await openUserContext(browser, harness, { id: userBId, name: "Bob", jwt: jwtB });

    try {
      await Promise.all([peerA.page.goto(`/b/${boardId}`), peerB.page.goto(`/b/${boardId}`)]);
      await expect(peerA.page.getByTestId("connection-status-chip")).toHaveText("Connected");
      await expect(peerB.page.getByTestId("connection-status-chip")).toHaveText("Connected");

      const box = await peerA.page.getByLabel("Interactive whiteboard canvas").boundingBox();
      expect(box).not.toBeNull();
      if (box === null) return;
      const cx = box.x + box.width / 2;
      const cy = box.y + box.height / 2;

      // Alice draws a shared rectangle
      await peerA.page.keyboard.press("r");
      await peerA.page.mouse.move(cx - 50, cy - 50);
      await peerA.page.mouse.down();
      await peerA.page.mouse.move(cx + 50, cy + 50, { steps: 4 });
      await peerA.page.mouse.up();

      // Both select the same rectangle (away from corner/midpoint resize handles)
      await peerA.page.keyboard.press("v");
      await peerB.page.keyboard.press("v");
      await peerA.page.mouse.click(cx - 25, cy - 50);
      await expect(peerA.page.getByRole("button", { name: "Delete (Del)" })).toBeVisible();
      await expect(async () => {
        await peerB.page.mouse.click(cx - 25, cy - 50);
        await expect(peerB.page.getByRole("button", { name: "Delete (Del)" })).toBeVisible({
          timeout: 300,
        });
      }).toPass({ timeout: 3000 });

      // Concurrent edit: Alice recolors to Red AND moves left; Bob moves right simultaneously
      await Promise.all([
        (async () => {
          await peerA.page.getByRole("button", { name: "Color: Red" }).click();
          await peerA.page.mouse.move(cx - 25, cy - 50);
          await peerA.page.mouse.down();
          await peerA.page.mouse.move(cx - 105, cy - 20, { steps: 5 });
          await peerA.page.mouse.up();
        })(),
        (async () => {
          await peerB.page.mouse.move(cx - 25, cy - 50);
          await peerB.page.mouse.down();
          await peerB.page.mouse.move(cx + 65, cy + 40, { steps: 5 });
          await peerB.page.mouse.up();
        })(),
      ]);

      await peerA.page.keyboard.press("Escape");
      await peerB.page.keyboard.press("Escape");

      // Both canvases must converge to the exact same rendered state once idle cursors fade
      await expect(async () => {
        const snapA = await getCanvasSnapshot(peerA.page);
        const snapB = await getCanvasSnapshot(peerB.page);
        expect(snapA.length).toBeGreaterThan(100);
        expect(snapA).toBe(snapB);
      }).toPass({ timeout: 8000 });
    } finally {
      await peerA.context.close();
      await peerB.context.close();
      await harness.deleteBoard(jwtA, boardId).catch(() => undefined);
    }
  });

  test("Phase 10 Gate: live presence, <100ms cursor E2E latency, selection outline, live-region, and leave", async ({
    browser,
  }) => {
    const boardId = await createSharedBoard("E2E Phase 10 Presence");
    const peerA = await openUserContext(browser, harness, {
      id: userAId,
      name: "Alice",
      jwt: jwtA,
    });
    const peerB = await openUserContext(browser, harness, { id: userBId, name: "Bob", jwt: jwtB });

    try {
      let measureStartedAt = 0;
      const cursorLatenciesMs: number[] = [];

      peerB.page.on("websocket", (ws) => {
        ws.on("framereceived", ({ payload }) => {
          if (
            payload instanceof Uint8Array &&
            payload[0] === 0x11 &&
            (payload[1] ?? 0) > 0 &&
            measureStartedAt > 0
          ) {
            cursorLatenciesMs.push(performance.now() - measureStartedAt);
          }
        });
      });

      // Alice joins first, then Bob joins so live-region announcement on Alice is deterministic.
      await peerA.page.goto(`/b/${boardId}`);
      await expect(peerA.page.getByTestId("connection-status-chip")).toHaveText("Connected");

      await peerB.page.goto(`/b/${boardId}`);
      await expect(peerB.page.getByTestId("connection-status-chip")).toHaveText("Connected");

      await expect(peerA.page.getByTestId("presence-avatar-stack")).toBeVisible();
      await expect(peerA.page.getByLabel("2 collaborators")).toBeVisible();
      await expect(peerB.page.getByLabel("2 collaborators")).toBeVisible();
      await expect(peerA.page.getByRole("status")).toHaveText("Bob joined.");

      const boxA = await peerA.page.getByLabel("Interactive whiteboard canvas").boundingBox();
      expect(boxA).not.toBeNull();
      if (boxA === null) return;
      const cx = boxA.x + boxA.width / 2;
      const cy = boxA.y + boxA.height / 2;

      const snapBeforeCursor = await getCanvasSnapshot(peerB.page);

      // Move Alice's pointer to render remote cursor on Bob and measure localhost E2E latency
      measureStartedAt = performance.now();
      await peerA.page.mouse.move(cx - 80, cy - 60);
      await expect(() => {
        expect(cursorLatenciesMs.length).toBeGreaterThanOrEqual(1);
      }).toPass({ timeout: 2000 });
      expect(Math.min(...cursorLatenciesMs)).toBeLessThan(100);

      await expect(async () => {
        const snapWithCursor = await getCanvasSnapshot(peerB.page);
        expect(snapWithCursor).not.toBe(snapBeforeCursor);
      }).toPass({ timeout: 2000 });

      // Alice draws a rectangle and selects it -> Bob renders remote selection outline + name tag
      await peerA.page.keyboard.press("r");
      await peerA.page.mouse.move(cx - 50, cy - 40);
      await peerA.page.mouse.down();
      await peerA.page.mouse.move(cx + 50, cy + 40, { steps: 3 });
      await peerA.page.mouse.up();

      await peerA.page.keyboard.press("v");
      await peerA.page.mouse.click(cx - 20, cy - 40);
      await expect(peerA.page.getByRole("button", { name: "Delete (Del)" })).toBeVisible();

      // Wait for Bob to receive the shape and Alice's selection outline, then compare after Alice deselects
      await expect(
        peerB.page.getByText("Pick a tool and start drawing. Press ? for shortcuts."),
      ).toBeHidden({ timeout: 2000 });
      await peerB.page.waitForTimeout(120);
      const snapWithRemoteSelection = await getCanvasSnapshot(peerB.page);

      await peerA.page.keyboard.press("Escape");
      await expect(async () => {
        const snapAfterDeselect = await getCanvasSnapshot(peerB.page);
        expect(snapAfterDeselect).not.toBe(snapWithRemoteSelection);
      }).toPass({ timeout: 2000 });

      // Move Bob's cursor onto Alice's canvas, then close Bob -> avatar stack, live region, and cursor clear
      const snapAliceBeforeBobCursor = await getCanvasSnapshot(peerA.page);
      await peerB.page.mouse.move(cx + 40, cy + 30);
      let snapAliceWithBobCursor = snapAliceBeforeBobCursor;
      await expect(async () => {
        snapAliceWithBobCursor = await getCanvasSnapshot(peerA.page);
        expect(snapAliceWithBobCursor).not.toBe(snapAliceBeforeBobCursor);
      }).toPass({ timeout: 2000 });

      await peerB.context.close();

      await expect(peerA.page.getByLabel("1 collaborators")).toBeVisible({ timeout: 3000 });
      await expect(peerA.page.getByRole("status")).toHaveText("Bob left.");
      await expect(async () => {
        const snapAliceAfterLeave = await getCanvasSnapshot(peerA.page);
        expect(snapAliceAfterLeave).not.toBe(snapAliceWithBobCursor);
      }).toPass({ timeout: 2000 });
    } finally {
      await peerA.context.close();
      await peerB.context.close();
      await harness.deleteBoard(jwtA, boardId).catch(() => undefined);
    }
  });

  test("Gate: killing server mid-session triggers auto-reconnect and full resync", async ({
    browser,
  }) => {
    const boardId = await createSharedBoard("E2E Collab Kill Server Resync");
    const peerA = await openUserContext(browser, harness, {
      id: userAId,
      name: "Alice",
      jwt: jwtA,
    });
    const peerB = await openUserContext(browser, harness, { id: userBId, name: "Bob", jwt: jwtB });

    try {
      await Promise.all([peerA.page.goto(`/b/${boardId}`), peerB.page.goto(`/b/${boardId}`)]);
      await expect(peerA.page.getByTestId("connection-status-chip")).toHaveText("Connected");
      await expect(peerB.page.getByTestId("connection-status-chip")).toHaveText("Connected");

      const box = await peerA.page.getByLabel("Interactive whiteboard canvas").boundingBox();
      expect(box).not.toBeNull();
      if (box === null) return;
      const cx = box.x + box.width / 2;
      const cy = box.y + box.height / 2;

      // Kill server mid-session
      await harness.killServer();
      await expect(peerA.page.getByTestId("connection-status-chip")).toHaveText("Reconnecting…");
      await expect(peerB.page.getByTestId("connection-status-chip")).toHaveText("Reconnecting…");

      // Alice draws a rectangle while the server is down
      await peerA.page.keyboard.press("r");
      await peerA.page.mouse.move(cx - 40, cy - 40);
      await peerA.page.mouse.down();
      await peerA.page.mouse.move(cx + 40, cy + 40, { steps: 4 });
      await peerA.page.mouse.up();

      // Restart server -> both auto-reconnect and resync Alice's offline rectangle to Bob
      await harness.restartServer();
      await expect(peerA.page.getByTestId("connection-status-chip")).toHaveText("Connected", {
        timeout: 15_000,
      });
      await expect(peerB.page.getByTestId("connection-status-chip")).toHaveText("Connected", {
        timeout: 15_000,
      });

      await expect(
        peerB.page.getByText("Pick a tool and start drawing. Press ? for shortcuts."),
      ).toBeHidden({ timeout: 5000 });

      await expect(async () => {
        const snapA = await getCanvasSnapshot(peerA.page);
        const snapB = await getCanvasSnapshot(peerB.page);
        expect(snapA.length).toBeGreaterThan(100);
        expect(snapA).toBe(snapB);
      }).toPass({ timeout: 5000 });
    } finally {
      await peerA.context.close();
      await peerB.context.close();
      await harness.deleteBoard(jwtA, boardId).catch(() => undefined);
    }
  });
});
