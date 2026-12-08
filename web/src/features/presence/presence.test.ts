import { afterEach, describe, expect, it, vi } from "vitest";
import {
  CROWDED_PEER_THRESHOLD,
  CURSOR_FADE_OUT_MS,
  CURSOR_IDLE_FADE_MS,
  PRESENCE_COLORS,
  PresenceManager,
  PresenceSendThrottler,
  contrastLabelColor,
  hashObjectId,
  hashSelectionIds,
  presenceColorForUser,
  relativeLuminance,
} from "./index";

describe("presence colors & selection hashing", () => {
  it("assigns deterministic DESIGN_SYSTEM colors from hash(userId) % 8", () => {
    const palette = new Set<string>(PRESENCE_COLORS);
    const seen = new Set<string>();

    for (let i = 0; i < 64; i += 1) {
      const hex = i.toString(16).padStart(12, "0");
      const uid = `01930000-0000-7000-8000-${hex}`;
      const color = presenceColorForUser(uid);
      expect(palette.has(color)).toBe(true);
      expect(presenceColorForUser(uid.toUpperCase())).toBe(color);
      seen.add(color);
    }

    expect(seen.size).toBe(PRESENCE_COLORS.length);
  });

  it("picks white or black label text with >= 4.5:1 WCAG contrast for every presence color", () => {
    for (const bg of PRESENCE_COLORS) {
      const fg = contrastLabelColor(bg);
      const bgLum = relativeLuminance(bg);
      const fgLum = relativeLuminance(fg);
      expect(bgLum).not.toBeNull();
      expect(fgLum).not.toBeNull();
      if (bgLum === null || fgLum === null) continue;
      const ratio = (Math.max(bgLum, fgLum) + 0.05) / (Math.min(bgLum, fgLum) + 0.05);
      expect(ratio).toBeGreaterThanOrEqual(4.5);
    }
  });

  it("hashes object IDs deterministically and returns 0 for empty selection", () => {
    expect(hashSelectionIds(new Set())).toBe(0);
    const a = hashSelectionIds(new Set(["obj-b", "obj-a"]));
    const b = hashSelectionIds(new Set(["obj-a", "obj-b"]));
    expect(a).toBe(b);
    expect(a).toBe(hashObjectId("obj-a"));
    expect(a).not.toBe(0);
  });
});

describe("PresenceSendThrottler", () => {
  afterEach(() => {
    vi.useRealTimers();
  });

  it("throttles rapid cursor updates to <= 30 Hz and emits latest trailing position", () => {
    vi.useFakeTimers();
    vi.setSystemTime(1_000);
    const sent: { clientSeq: number; x: number; y: number }[] = [];
    const throttler = new PresenceSendThrottler((msg) =>
      sent.push({ clientSeq: msg.clientSeq, x: msg.x, y: msg.y }),
    );

    throttler.push({ x: 10, y: 20, tool: 1, selectionHash: 0 });
    expect(sent).toEqual([{ clientSeq: 1, x: 10, y: 20 }]);

    vi.advanceTimersByTime(10);
    throttler.push({ x: 30, y: 40, tool: 1, selectionHash: 0 });
    vi.advanceTimersByTime(10);
    throttler.push({ x: 50, y: 60, tool: 1, selectionHash: 42 });
    // Still within 35 ms throttle window -> not yet emitted.
    expect(sent).toHaveLength(1);

    vi.advanceTimersByTime(15);
    expect(sent).toEqual([
      { clientSeq: 1, x: 10, y: 20 },
      { clientSeq: 2, x: 50, y: 60 },
    ]);

    // Ignores non-finite coordinates
    throttler.push({ x: Number.NaN, y: 10, tool: 0, selectionHash: 0 });
    expect(sent).toHaveLength(2);

    throttler.dispose();
  });
});

describe("PresenceManager", () => {
  it("tracks joins, leaves, deduplicates collaborators, interpolates cursors, and fades after 5s", () => {
    const manager = new PresenceManager();
    const res1 = manager.applyBatch(
      {
        joins: [
          {
            connId: 1,
            userId: "01930000-0000-7000-8000-000000000001",
            name: "Alice",
            color: "#e5484d",
          },
          {
            connId: 2,
            userId: "01930000-0000-7000-8000-000000000001",
            name: "Alice",
            color: "#e5484d",
          },
        ],
        cursors: [{ connId: 1, x: 0, y: 0, tool: 1, selectionHash: 99 }],
        leaves: [],
      },
      1_000,
    );

    expect(res1.joinedNames).toEqual(["Alice", "Alice"]);
    expect(res1.peersChanged).toBe(true);
    expect(manager.getCollaborators()).toHaveLength(1);

    // Move target to (100, 0) at t=1050
    manager.applyBatch(
      {
        joins: [],
        cursors: [{ connId: 1, x: 100, y: 0, tool: 1, selectionHash: 99 }],
        leaves: [],
      },
      1_050,
    );

    // Step 20ms later -> interpolated between 0 and 100 (no jump)
    const snapMid = manager.stepAndCollectRenderState(1_070, false, { x: 0, y: 0, zoom: 1 }, null);
    expect(snapMid.cursors).toHaveLength(1);
    expect(snapMid.cursors[0]?.x).toBeGreaterThan(0);
    expect(snapMid.cursors[0]?.x).toBeLessThan(100);
    expect(snapMid.cursors[0]?.opacity).toBe(1);
    expect(snapMid.cursors[0]?.showLabel).toBe(true);
    expect(snapMid.selections).toHaveLength(1);
    expect(snapMid.needsMoreFrames).toBe(true);

    // Reduced motion snaps immediately
    const snapReduced = manager.stepAndCollectRenderState(
      1_080,
      true,
      { x: 0, y: 0, zoom: 1 },
      null,
    );
    expect(snapReduced.cursors[0]?.x).toBe(100);

    // Idle after 5s + half fade (300ms / 2 = 150ms) -> opacity ~ 0.5
    const snapFading = manager.stepAndCollectRenderState(
      1_050 + CURSOR_IDLE_FADE_MS + CURSOR_FADE_OUT_MS / 2,
      false,
      { x: 0, y: 0, zoom: 1 },
      null,
    );
    expect(snapFading.cursors[0]?.opacity).toBeCloseTo(0.5, 2);

    // Fully faded after 5s + 300ms
    const snapGone = manager.stepAndCollectRenderState(
      1_050 + CURSOR_IDLE_FADE_MS + CURSOR_FADE_OUT_MS + 10,
      false,
      { x: 0, y: 0, zoom: 1 },
      null,
    );
    expect(snapGone.cursors).toHaveLength(0);

    const resLeave = manager.applyBatch({ joins: [], cursors: [], leaves: [1] }, 8_000);
    expect(resLeave.leftNames).toEqual(["Alice"]);
    expect(resLeave.peersChanged).toBe(true);
    expect(manager.getCollaborators()).toHaveLength(1);
  });

  it("hides cursor labels when > 12 peers are present unless hovered", () => {
    const manager = new PresenceManager();
    const total = CROWDED_PEER_THRESHOLD + 1;
    const joins = Array.from({ length: total }, (_, idx) => ({
      connId: idx + 1,
      userId: `01930000-0000-7000-8000-${String(idx + 1).padStart(12, "0")}`,
      name: `User ${String(idx + 1)}`,
      color: "#3e63dd",
    }));
    const cursors = Array.from({ length: total }, (_, idx) => ({
      connId: idx + 1,
      x: idx * 100,
      y: 100,
      tool: 0,
      selectionHash: 0,
    }));

    manager.applyBatch({ joins, cursors, leaves: [] }, 1_000);

    // Hover near connId 3 at (200, 100)
    const snap = manager.stepAndCollectRenderState(
      1_016,
      true,
      { x: 0, y: 0, zoom: 1 },
      { x: 205, y: 105 },
    );

    expect(snap.cursors).toHaveLength(total);
    const hovered = snap.cursors.find((c) => c.connId === 3);
    const others = snap.cursors.filter((c) => c.connId !== 3);
    expect(hovered?.showLabel).toBe(true);
    expect(others.every((c) => !c.showLabel)).toBe(true);
  });
});
