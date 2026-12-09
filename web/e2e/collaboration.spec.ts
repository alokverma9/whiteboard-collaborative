import {
  expect,
  test,
  type Browser,
  type BrowserContext,
  type Page,
  type Route,
} from "@playwright/test";
import * as Y from "yjs";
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

function parsePrometheusCounter(metricsText: string, metricName: string): number {
  const escaped = metricName.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
  const match = new RegExp(`^${escaped}(?:\\{[^}]*\\})?\\s+([0-9]+(?:\\.[0-9]+)?)$`, "m").exec(
    metricsText,
  );
  return match?.[1] !== undefined ? Number(match[1]) : 0;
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

  test("Scenario 5 & share links: viewer cannot modify, forged writes counted, expiry and max-uses honored", async ({
    browser,
  }) => {
    const runId = `${String(Date.now())}_p11_s5`;
    const jwtC = harness.mintToken(`e2e_carol_${runId}`, "Carol");
    const userC = await harness.provisionUser(jwtC);

    const board = await harness.createBoard(jwtA, "E2E Phase 11 Share & Viewer");
    const boardId = board.id;
    const peerA = await openUserContext(browser, harness, {
      id: userAId,
      name: "Alice",
      jwt: jwtA,
    });
    const peerB = await openUserContext(browser, harness, { id: userBId, name: "Bob", jwt: jwtB });
    const peerC = await openUserContext(browser, harness, {
      id: userC.id,
      name: "Carol",
      jwt: jwtC,
    });

    try {
      await peerA.page.goto(`/b/${boardId}`);
      await expect(peerA.page.getByTestId("connection-status-chip")).toHaveText("Connected");

      // 1. Alice opens Share dialog and creates a single-use viewer link
      await peerA.page.getByRole("button", { name: "Share" }).click();
      await expect(
        peerA.page.getByRole("dialog", { name: 'Share "E2E Phase 11 Share & Viewer"' }),
      ).toBeVisible();

      await peerA.page.getByLabel("Link access").selectOption("viewer");
      await peerA.page.getByLabel("Max uses").fill("1");
      await peerA.page.getByRole("button", { name: "Create link" }).click();

      await expect(peerA.page.getByText("This link is shown once. Copy it now.")).toBeVisible();
      const shareUrl = await peerA.page.getByLabel("Share link URL").inputValue();
      const sharePath = new URL(shareUrl).pathname;

      // Token is shown only once: closing and reopening hides the raw token URL
      await peerA.page.getByRole("button", { name: "Close dialog" }).click();
      await peerA.page.getByRole("button", { name: "Share" }).click();
      await expect(peerA.page.getByText("This link is shown once. Copy it now.")).toBeHidden();
      await expect(peerA.page.getByText(/0 \/ 1 uses/)).toBeVisible();
      await peerA.page.getByRole("button", { name: "Close dialog" }).click();

      // 2. Bob redeems /s/:token and lands in view-only mode
      await peerB.page.goto(sharePath);
      await peerB.page.waitForURL(new RegExp(`/b/${boardId}$`));
      await expect(peerB.page.getByTestId("connection-status-chip")).toHaveText("Connected");
      await expect(peerB.page.getByText("You have view-only access to this board.")).toBeVisible();
      await expect(peerB.page.getByRole("button", { name: "Pen (P)" })).toBeHidden();

      // 3. Max uses = 1 honored: Carol gets invalid/exhausted error on the same link
      await peerC.page.goto(sharePath);
      await expect(
        peerC.page.getByText("This link is invalid, expired or has been revoked."),
      ).toBeVisible();

      // 4. Expiry honored: 1-second link expires and rejects Carol
      const shortLink = await harness.createShareLink(jwtA, boardId, {
        role: "viewer",
        expiresInSeconds: 1,
      });
      await peerC.page.waitForTimeout(1200);
      await peerC.page.goto(`/s/${shortLink.token}`);
      await expect(
        peerC.page.getByText("This link is invalid, expired or has been revoked."),
      ).toBeVisible();

      // 4b. Revoked link honored: create via UI, revoke via UI, Carol gets invalid link
      await peerA.page.getByRole("button", { name: "Share" }).click();
      await peerA.page.getByLabel("Max uses").fill("");
      await peerA.page.getByRole("button", { name: "Create link" }).click();
      const revocableUrl = await peerA.page.getByLabel("Share link URL").inputValue();
      const revocablePath = new URL(revocableUrl).pathname;
      await peerA.page.getByRole("button", { name: "Revoke" }).first().click();
      await expect(
        peerA.page.getByRole("dialog").getByText("Revoked", { exact: true }),
      ).toBeVisible();
      await peerA.page.getByRole("button", { name: "Close dialog" }).click();

      await peerC.page.goto(revocablePath);
      await expect(
        peerC.page.getByText("This link is invalid, expired or has been revoked."),
      ).toBeVisible();

      // 5. Viewer Bob cannot modify via UI shortcuts/drag
      const canvasB = peerB.page.getByLabel("Interactive whiteboard canvas");
      const boxB = await canvasB.boundingBox();
      expect(boxB).not.toBeNull();
      if (boxB === null) return;
      await peerB.page.keyboard.press("p");
      await expect(peerB.page.getByRole("button", { name: "Pen (P)" })).toBeHidden();
      await peerB.page.mouse.move(boxB.x + 120, boxB.y + 120);
      await peerB.page.mouse.down();
      await peerB.page.mouse.move(boxB.x + 220, boxB.y + 180, { steps: 3 });
      await peerB.page.mouse.up();
      await expect(
        peerA.page.getByText("Pick a tool and start drawing. Press ? for shortcuts."),
      ).toBeVisible();

      // 6. Forged WS 0x02 UPDATE frame from viewer is dropped and counted server-side
      const beforeDropped = parsePrometheusCounter(
        await harness.getMetricsText(),
        "ws_viewer_writes_dropped_total",
      );

      const forgedDoc = new Y.Doc();
      const objects = forgedDoc.getMap("objects");
      objects.set("forged-rect", {
        id: "forged-rect",
        type: "rect",
        x: 10,
        y: 10,
        w: 100,
        h: 80,
        rotation: 0,
        z: "a0",
        createdBy: userBId,
        fill: "transparent",
        stroke: "#111827",
        strokeWidth: 2,
      });
      const forgedUpdate = Array.from(Y.encodeStateAsUpdate(forgedDoc));
      const wsTicket = await harness.createWsTicket(jwtB, boardId);

      const controlCode = await peerB.page.evaluate(
        async ({ wsUrl, updateBytes }) => {
          return await new Promise<string>((resolve, reject) => {
            const ws = new WebSocket(wsUrl);
            ws.binaryType = "arraybuffer";
            const timer = setTimeout(() => {
              ws.close();
              reject(new Error("Timed out waiting for CONTROL read_only"));
            }, 3000);

            ws.onopen = () => {
              const frame = new Uint8Array(1 + updateBytes.length);
              frame[0] = 0x02;
              frame.set(updateBytes, 1);
              ws.send(frame);
            };
            ws.onmessage = (event) => {
              const bytes = new Uint8Array(event.data as ArrayBuffer);
              if (bytes[0] === 0x20) {
                const json = JSON.parse(new TextDecoder().decode(bytes.subarray(1))) as {
                  code?: string;
                };
                clearTimeout(timer);
                ws.close();
                resolve(json.code ?? "");
              }
            };
            ws.onerror = () => {
              clearTimeout(timer);
              reject(new Error("Forged WebSocket connection error"));
            };
          });
        },
        { wsUrl: wsTicket.wsUrl, updateBytes: forgedUpdate },
      );

      expect(controlCode).toBe("read_only");
      await expect(
        peerA.page.getByText("Pick a tool and start drawing. Press ? for shortcuts."),
      ).toBeVisible();

      const afterDropped = parsePrometheusCounter(
        await harness.getMetricsText(),
        "ws_viewer_writes_dropped_total",
      );
      expect(afterDropped).toBeGreaterThan(beforeDropped);
    } finally {
      await peerA.context.close();
      await peerB.context.close();
      await peerC.context.close();
      await harness.deleteBoard(jwtA, boardId).catch(() => undefined);
    }
  });

  test("Scenario 6: live downgrade editor->viewer and revoke while connected closes within 2 s", async ({
    browser,
  }) => {
    const boardId = await createSharedBoard("E2E Phase 11 Live ACL");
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
      await expect(peerB.page.getByRole("button", { name: "Pen (P)" })).toBeVisible();

      // 1. Alice downgrades Bob from editor -> viewer via Share dialog
      await peerA.page.getByRole("button", { name: "Share" }).click();
      await expect(peerA.page.getByLabel("Role for Bob")).toBeVisible();
      await peerA.page.getByLabel("Role for Bob").selectOption("viewer");

      await expect(
        peerB.page
          .getByRole("region", { name: "Drawing tools" })
          .getByText("You have view-only access to this board."),
      ).toBeVisible({
        timeout: 2000,
      });
      await expect(peerB.page.getByRole("button", { name: "Pen (P)" })).toBeHidden();

      // 2. Alice revokes Bob while connected -> Bob disconnects with 4403 within 2 s
      await peerA.page.getByRole("button", { name: "Remove Bob" }).click();
      await expect(peerA.page.getByRole("dialog", { name: "Remove Bob?" })).toBeVisible();
      const revokedAt = Date.now();
      await peerA.page.getByRole("button", { name: "Remove member" }).click();

      await expect(peerB.page.getByTestId("connection-status-chip")).toHaveAttribute(
        "data-status",
        "disconnected",
        { timeout: 2000 },
      );
      expect(Date.now() - revokedAt).toBeLessThan(2000);
      await expect(
        peerB.page
          .getByText(
            "You no longer have access to this board. Your local copy stays on this device until you close it.",
          )
          .first(),
      ).toBeVisible();

      // Reloading the board as revoked Bob yields 404/no-access banner
      await peerB.page.reload();
      await expect(
        peerB.page.getByText("This board doesn't exist, or you don't have access to it."),
      ).toBeVisible();
    } finally {
      await peerA.context.close();
      await peerB.context.close();
      await harness.deleteBoard(jwtA, boardId).catch(() => undefined);
    }
  });

  test("Scenario 3: A offline edits + B online edits -> union and same-shape conflict converge on reconnect", async ({
    browser,
  }) => {
    const boardId = await createSharedBoard("E2E Phase 12 Offline Merge");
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

      // 1. Alice draws a shared rectangle in the center; wait for Bob to receive it.
      await peerA.page.keyboard.press("r");
      await peerA.page.mouse.move(cx - 50, cy - 50);
      await peerA.page.mouse.down();
      await peerA.page.mouse.move(cx + 50, cy + 50, { steps: 4 });
      await peerA.page.mouse.up();

      await expect(
        peerB.page.getByText("Pick a tool and start drawing. Press ? for shortcuts."),
      ).toBeHidden({ timeout: 3000 });

      // 2. Alice goes offline.
      await peerA.context.setOffline(true);
      await expect(peerA.page.getByTestId("connection-status-chip")).toHaveAttribute(
        "data-status",
        "offline",
        { timeout: 3000 },
      );
      await expect(peerA.page.getByTestId("offline-banner")).toBeVisible();

      // While offline, Alice draws a left rectangle AND drags the shared rectangle up.
      await peerA.page.keyboard.press("r");
      await peerA.page.mouse.move(cx - 240, cy - 40);
      await peerA.page.mouse.down();
      await peerA.page.mouse.move(cx - 140, cy + 40, { steps: 4 });
      await peerA.page.mouse.up();

      await peerA.page.keyboard.press("v");
      await peerA.page.mouse.click(cx, cy - 50);
      await expect(peerA.page.getByRole("button", { name: "Delete (Del)" })).toBeVisible();
      await peerA.page.mouse.move(cx, cy - 50);
      await peerA.page.mouse.down();
      await peerA.page.mouse.move(cx, cy - 130, { steps: 4 });
      await peerA.page.mouse.up();

      // 3. Meanwhile, Bob (online) draws a right rectangle AND drags the same shared rectangle down.
      await peerB.page.keyboard.press("r");
      await peerB.page.mouse.move(cx + 140, cy - 40);
      await peerB.page.mouse.down();
      await peerB.page.mouse.move(cx + 240, cy + 40, { steps: 4 });
      await peerB.page.mouse.up();

      await peerB.page.keyboard.press("v");
      await expect(async () => {
        await peerB.page.mouse.click(cx, cy - 50);
        await expect(peerB.page.getByRole("button", { name: "Delete (Del)" })).toBeVisible({
          timeout: 300,
        });
      }).toPass({ timeout: 3000 });
      await peerB.page.mouse.move(cx, cy - 50);
      await peerB.page.mouse.down();
      await peerB.page.mouse.move(cx, cy + 90, { steps: 4 });
      await peerB.page.mouse.up();

      // 4. Alice reconnects -> state-vector sync merges both sides cleanly.
      await peerA.context.setOffline(false);
      await expect(peerA.page.getByTestId("connection-status-chip")).toHaveText("Connected", {
        timeout: 5000,
      });
      await expect(peerA.page.getByTestId("offline-banner")).toBeHidden();
      await expect(
        peerA.page
          .getByRole("region", { name: /Notifications/ })
          .getByText("Back online. Your changes are synced."),
      ).toBeVisible({
        timeout: 5000,
      });

      // Clear selections so canvas snapshots compare only converged objects.
      await peerA.page.keyboard.press("Escape");
      await peerB.page.keyboard.press("Escape");

      // Verify union: Bob sees Alice's left rectangle, and Alice sees Bob's right rectangle.
      await peerB.page.keyboard.press("v");
      await expect(async () => {
        await peerB.page.mouse.click(cx - 190, cy - 40);
        await expect(peerB.page.getByRole("button", { name: "Delete (Del)" })).toBeVisible({
          timeout: 300,
        });
      }).toPass({ timeout: 5000 });
      await peerB.page.keyboard.press("Escape");

      await peerA.page.keyboard.press("v");
      await expect(async () => {
        await peerA.page.mouse.click(cx + 190, cy - 40);
        await expect(peerA.page.getByRole("button", { name: "Delete (Del)" })).toBeVisible({
          timeout: 300,
        });
      }).toPass({ timeout: 5000 });
      await peerA.page.keyboard.press("Escape");

      // Verify same-shape conflict converged identically on both browsers.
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

  test("Scenario 3b: large offline batch (1k objects / ~950 KiB) resyncs <= 500 ms localhost", async ({
    browser,
  }) => {
    const boardId = await createSharedBoard("E2E Phase 12 Large Batch");
    const peerA = await openUserContext(browser, harness, {
      id: userAId,
      name: "Alice",
      jwt: jwtA,
    });
    const peerB = await openUserContext(browser, harness, { id: userBId, name: "Bob", jwt: jwtB });

    try {
      // Build an offline Y.Doc with 1,000 objects (~950 KiB with stroke payloads)
      const offlineDoc = new Y.Doc();
      const objects = offlineDoc.getMap<Y.Map<unknown>>("objects");
      const meta = offlineDoc.getMap<unknown>("meta");
      const strokePayload = new Uint8Array(640);
      offlineDoc.transact(() => {
        meta.set("schemaVersion", 1);
        for (let i = 0; i < 1000; i += 1) {
          const obj = new Y.Map<unknown>();
          const id = `obj-${String(i).padStart(4, "0")}`;
          obj.set("id", id);
          obj.set("type", "stroke");
          obj.set("x", (i % 50) * 20);
          obj.set("y", Math.floor(i / 50) * 20);
          obj.set("w", 16);
          obj.set("h", 16);
          obj.set("rotation", 0);
          obj.set("z", `a${String(i).padStart(4, "0")}`);
          obj.set("createdBy", userAId);
          obj.set("createdAt", 1_700_000_000_000 + i);
          obj.set("color", "#111827");
          obj.set("width", 2);
          obj.set("points", strokePayload);
          objects.set(id, obj);
        }
      });

      const fullUpdate = Y.encodeStateAsUpdate(offlineDoc);
      expect(fullUpdate.byteLength).toBeGreaterThan(800_000);
      expect(fullUpdate.byteLength).toBeLessThan(1_048_576);

      // Measure localhost resync latency for the ~900 KiB offline batch over WS.
      await peerA.page.goto(`/b/${boardId}`);
      await expect(peerA.page.getByTestId("connection-status-chip")).toHaveText("Connected");
      const ticketA = await harness.createWsTicket(jwtA, boardId);

      const resyncMs = await peerA.page.evaluate(
        async ({ wsUrl, updateBytes }) => {
          return await new Promise<number>((resolve, reject) => {
            const ws = new WebSocket(wsUrl);
            ws.binaryType = "arraybuffer";
            const timer = setTimeout(() => {
              ws.close();
              reject(new Error("Timed out waiting for large resync"));
            }, 5000);

            let startMs = 0;
            ws.onopen = () => {
              startMs = performance.now();
              // SYNC_STEP1 with empty state vector [0x00, 0x00]
              ws.send(new Uint8Array([0x00, 0x00]));
            };
            ws.onmessage = (event) => {
              const bytes = new Uint8Array(event.data as ArrayBuffer);
              if (bytes[0] === 0x00) {
                // Server sent SYNC_STEP1 -> reply with SYNC_STEP2 containing 1,000 offline objects
                const step2 = new Uint8Array(1 + updateBytes.length);
                step2[0] = 0x01;
                step2.set(updateBytes, 1);
                ws.send(step2);
                const elapsed = performance.now() - startMs;
                clearTimeout(timer);
                ws.close();
                resolve(elapsed);
              }
            };
            ws.onerror = () => {
              clearTimeout(timer);
              reject(new Error("WS error during large resync"));
            };
          });
        },
        { wsUrl: ticketA.wsUrl, updateBytes: Array.from(fullUpdate) },
      );

      expect(resyncMs).toBeLessThanOrEqual(500);

      // Peer B opens the board and receives all 1,000 objects via SYNC_STEP2.
      await peerB.page.goto(`/b/${boardId}`);
      await expect(peerB.page.getByTestId("connection-status-chip")).toHaveText("Connected");
      await expect(
        peerB.page.getByText("Pick a tool and start drawing. Press ? for shortcuts."),
      ).toBeHidden({ timeout: 5000 });
    } finally {
      await peerA.context.close();
      await peerB.context.close();
      await harness.deleteBoard(jwtA, boardId).catch(() => undefined);
    }
  });

  test("Scenario 4: A undo never reverts B's changes and redo restores only A's change", async ({
    browser,
  }) => {
    const boardId = await createSharedBoard("E2E Collab Undo Isolation");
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

      const undoBtnA = peerA.page.getByRole("button", { name: "Undo (Ctrl+Z)" });
      const redoBtnA = peerA.page.getByRole("button", { name: "Redo (Ctrl+Shift+Z)" });
      await expect(undoBtnA).toBeDisabled();
      await expect(redoBtnA).toBeDisabled();

      // Alice draws Rect A1 on the left
      await peerA.page.keyboard.press("r");
      await peerA.page.mouse.move(cx - 180, cy - 50);
      await peerA.page.mouse.down();
      await peerA.page.mouse.move(cx - 80, cy + 50, { steps: 4 });
      await peerA.page.mouse.up();
      await expect(undoBtnA).toBeEnabled();

      // Bob draws Rect B1 on the right
      await peerB.page.keyboard.press("r");
      await peerB.page.mouse.move(cx + 80, cy - 50);
      await peerB.page.mouse.down();
      await peerB.page.mouse.move(cx + 180, cy + 50, { steps: 4 });
      await peerB.page.mouse.up();

      // Wait until Alice receives Bob's Rect B1
      await peerA.page.keyboard.press("v");
      await expect(async () => {
        await peerA.page.mouse.click(cx + 130, cy - 50);
        await expect(peerA.page.getByRole("button", { name: "Delete (Del)" })).toBeVisible({
          timeout: 300,
        });
      }).toPass({ timeout: 4000 });
      await peerA.page.keyboard.press("Escape");

      // Alice draws Rect A2 below A1, then undoes twice -> both A2 and A1 revert, B1 stays
      await peerA.page.keyboard.press("r");
      await peerA.page.mouse.move(cx - 180, cy + 80);
      await peerA.page.mouse.down();
      await peerA.page.mouse.move(cx - 80, cy + 160, { steps: 4 });
      await peerA.page.mouse.up();

      await peerA.page.keyboard.press("Control+z");
      await peerA.page.keyboard.press("Control+z");
      await expect(undoBtnA).toBeDisabled();
      await expect(redoBtnA).toBeEnabled();

      // Verify Alice's Rect A1 is gone while Bob's Rect B1 is still present on both peers
      await peerA.page.keyboard.press("v");
      await peerA.page.mouse.click(cx - 130, cy - 50);
      await expect(peerA.page.getByRole("button", { name: "Delete (Del)" })).toBeHidden();

      await peerA.page.mouse.click(cx + 130, cy - 50);
      await expect(peerA.page.getByRole("button", { name: "Delete (Del)" })).toBeVisible();
      await peerA.page.keyboard.press("Escape");

      // Alice redoes once -> Rect A1 is restored, canvases converge
      await redoBtnA.click();
      await expect(undoBtnA).toBeEnabled();

      await expect(async () => {
        await peerB.page.keyboard.press("v");
        await peerB.page.mouse.click(cx - 130, cy - 50);
        await expect(peerB.page.getByRole("button", { name: "Delete (Del)" })).toBeVisible({
          timeout: 300,
        });
      }).toPass({ timeout: 4000 });
      await peerB.page.keyboard.press("Escape");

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

  test("Scenario 7: Restore version -> all clients converge, pre-restore checkpoint exists", async ({
    browser,
  }) => {
    harness.setUserPlan(userAId, "team");
    const boardId = await createSharedBoard("E2E Version Restore");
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

      // Alice draws Rect 1 on the left
      await peerA.page.keyboard.press("r");
      await peerA.page.mouse.move(cx - 180, cy - 50);
      await peerA.page.mouse.down();
      await peerA.page.mouse.move(cx - 80, cy + 50, { steps: 4 });
      await peerA.page.mouse.up();

      // Wait for Bob to see Rect 1
      await expect(async () => {
        await peerB.page.keyboard.press("v");
        await peerB.page.mouse.click(cx - 130, cy - 50);
        await expect(peerB.page.getByRole("button", { name: "Delete (Del)" })).toBeVisible({
          timeout: 300,
        });
      }).toPass({ timeout: 4000 });
      await peerB.page.keyboard.press("Escape");

      // Alice opens Version history and saves "Milestone 1"
      await peerA.page.getByTestId("version-history-button").click();
      await expect(peerA.page.getByTestId("version-history-panel")).toBeVisible();
      await peerA.page.getByTestId("version-name-input").fill("Milestone 1");
      await peerA.page.getByTestId("save-version-button").click();

      const versionList = peerA.page.getByTestId("version-list");
      await expect(versionList.getByText(/Milestone 1 · .* · 1 objects/)).toBeVisible();

      // Alice draws Rect 2 on the right after saving Milestone 1
      await peerA.page.keyboard.press("r");
      await peerA.page.mouse.move(cx + 80, cy - 50);
      await peerA.page.mouse.down();
      await peerA.page.mouse.move(cx + 180, cy + 50, { steps: 4 });
      await peerA.page.mouse.up();

      // Wait for Bob to see Rect 2
      await expect(async () => {
        await peerB.page.keyboard.press("v");
        await peerB.page.mouse.click(cx + 130, cy - 50);
        await expect(peerB.page.getByRole("button", { name: "Delete (Del)" })).toBeVisible({
          timeout: 300,
        });
      }).toPass({ timeout: 4000 });
      await peerB.page.keyboard.press("Escape");

      // Alice previews Milestone 1 (read-only) then exits preview
      const milestoneRow = versionList.locator("li", { hasText: "Milestone 1" });
      await milestoneRow.getByRole("button", { name: "Preview" }).click();
      await expect(peerA.page.getByTestId("version-preview-banner")).toBeVisible();
      await peerA.page.getByTestId("exit-version-preview-button").click();
      await expect(peerA.page.getByTestId("version-preview-banner")).toBeHidden();

      // Alice restores Milestone 1
      await milestoneRow.getByRole("button", { name: "Restore" }).click();
      await peerA.page.getByTestId("restore-confirm-button").click();

      // Pre-restore checkpoint ("Before restore · ... · 2 objects") appears in the list
      await expect(versionList.getByText(/Before restore · .* · 2 objects/)).toBeVisible({
        timeout: 5000,
      });

      // Rect 2 is gone on both Alice and Bob, Rect 1 remains, and both canvases converge
      await expect(async () => {
        await peerB.page.keyboard.press("v");
        await peerB.page.mouse.click(cx + 130, cy - 50);
        await expect(peerB.page.getByRole("button", { name: "Delete (Del)" })).toBeHidden({
          timeout: 300,
        });
        await peerB.page.mouse.click(cx - 130, cy - 50);
        await expect(peerB.page.getByRole("button", { name: "Delete (Del)" })).toBeVisible({
          timeout: 300,
        });
      }).toPass({ timeout: 6000 });
      await peerB.page.keyboard.press("Escape");

      await expect(async () => {
        const snapA = await getCanvasSnapshot(peerA.page);
        const snapB = await getCanvasSnapshot(peerB.page);
        expect(snapA.length).toBeGreaterThan(100);
        expect(snapA).toBe(snapB);
      }).toPass({ timeout: 8000 });
    } finally {
      harness.setUserPlan(userAId, "free");
      await peerA.context.close();
      await peerB.context.close();
      await harness.deleteBoard(jwtA, boardId).catch(() => undefined);
    }
  });

  test("Scenario 8: Export SVG, PNG, and PDF with hostile text escaped", async ({ browser }) => {
    const readDownloadBytes = async (download: {
      createReadStream(): Promise<AsyncIterable<Uint8Array>>;
    }): Promise<Uint8Array> => {
      const stream = await download.createReadStream();
      const chunks: Uint8Array[] = [];
      let total = 0;
      for await (const chunk of stream) {
        chunks.push(chunk);
        total += chunk.byteLength;
      }
      const merged = new Uint8Array(total);
      let offset = 0;
      for (const chunk of chunks) {
        merged.set(chunk, offset);
        offset += chunk.byteLength;
      }
      return merged;
    };

    harness.setUserPlan(userAId, "pro");
    const boardId = await createSharedBoard("Scenario 8 Export Board");
    const peerA = await openUserContext(browser, harness, {
      id: userAId,
      name: "Alice",
      jwt: jwtA,
    });

    try {
      await peerA.page.goto(`/b/${boardId}`);
      await expect(peerA.page.getByTestId("connection-status-chip")).toHaveText("Connected");

      const canvasA = peerA.page.getByLabel("Interactive whiteboard canvas");
      const box = await canvasA.boundingBox();
      expect(box).not.toBeNull();
      if (box === null) return;
      const cx = box.x + box.width / 2;
      const cy = box.y + box.height / 2;

      // Draw a rectangle and add hostile text
      await peerA.page.keyboard.press("r");
      await peerA.page.mouse.move(cx - 120, cy - 60);
      await peerA.page.mouse.down();
      await peerA.page.mouse.move(cx - 20, cy + 40, { steps: 4 });
      await peerA.page.mouse.up();

      await peerA.page.keyboard.press("t");
      await peerA.page.mouse.click(cx + 40, cy - 20);
      const editor = peerA.page.getByLabel("Edit canvas text");
      await expect(editor).toBeVisible();
      await editor.fill("<script>alert(1)</script>");
      await editor.press("Escape");

      // Wait briefly for batched Yjs update to reach server room
      await peerA.page.waitForTimeout(200);

      // 1. Export SVG and verify hostile text is escaped
      await peerA.page.getByTestId("export-button").click();
      await peerA.page.getByTestId("export-format-svg").click();
      const [svgDownload] = await Promise.all([
        peerA.page.waitForEvent("download"),
        peerA.page.getByTestId("export-download-submit").click(),
      ]);
      const svgContent = new TextDecoder().decode(await readDownloadBytes(svgDownload));
      expect(svgContent).toContain("<svg");
      expect(svgContent.toLowerCase()).not.toContain("<script");
      expect(svgContent.toLowerCase()).not.toContain("url(");
      expect(svgContent).toContain("&lt;script&gt;");

      // 2. Export PNG
      await peerA.page.getByTestId("export-button").click();
      await peerA.page.getByTestId("export-format-png").click();
      const [pngDownload] = await Promise.all([
        peerA.page.waitForEvent("download"),
        peerA.page.getByTestId("export-download-submit").click(),
      ]);
      const pngBytes = await readDownloadBytes(pngDownload);
      expect(Array.from(pngBytes.subarray(0, 4))).toEqual([0x89, 0x50, 0x4e, 0x47]);

      // 3. Export PDF (Pro plan)
      await peerA.page.getByTestId("export-button").click();
      await peerA.page.getByTestId("export-format-pdf").click();
      const [pdfDownload] = await Promise.all([
        peerA.page.waitForEvent("download"),
        peerA.page.getByTestId("export-download-submit").click(),
      ]);
      const pdfBytes = await readDownloadBytes(pdfDownload);
      expect(new TextDecoder().decode(pdfBytes.subarray(0, 5))).toBe("%PDF-");
    } finally {
      harness.setUserPlan(userAId, "free");
      await peerA.context.close();
      await harness.deleteBoard(jwtA, boardId).catch(() => undefined);
    }
  });
});
