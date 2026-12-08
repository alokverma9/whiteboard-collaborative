import { worldToScreen, type Camera, type Point } from "../../lib/geometry";
import type { PresenceBatch, PresenceLocal } from "../../lib/ws";
import { contrastLabelColor, presenceColorForUser } from "./presence-colors";

/** Maximum client cursor emission rate <= 30 Hz (`API_SPEC.md`). */
export const CURSOR_SEND_INTERVAL_MS = 35;
/** Idle duration before a remote cursor fades out (`UI_UX_GUIDELINES.md` §6). */
export const CURSOR_IDLE_FADE_MS = 5_000;
/** Fade-out transition duration after hitting `CURSOR_IDLE_FADE_MS`. */
export const CURSOR_FADE_OUT_MS = 300;
/** Remote peer threshold above which cursor name labels hide unless hovered (`UI_UX_GUIDELINES.md` §6). */
export const CROWDED_PEER_THRESHOLD = 12;
/** Hover proximity radius in CSS pixels when crowded. */
export const CURSOR_HOVER_RADIUS_PX = 28;
/** Exponential smoothing time constant for cursor interpolation (ms). */
const INTERPOLATION_TAU_MS = 45;

export interface RemotePeerInfo {
  readonly connId: number;
  readonly userId: string;
  readonly name: string;
  readonly color: string;
}

export interface RemoteCursorRenderItem {
  readonly connId: number;
  readonly userId: string;
  readonly name: string;
  readonly color: string;
  readonly labelTextColor: "#ffffff" | "#000000";
  readonly x: number;
  readonly y: number;
  readonly tool: number;
  readonly opacity: number;
  readonly showLabel: boolean;
}

export interface RemoteSelectionRenderItem {
  readonly connId: number;
  readonly name: string;
  readonly color: string;
  readonly labelTextColor: "#ffffff" | "#000000";
  readonly objectHash: number;
}

interface RemotePeerEntry {
  readonly connId: number;
  readonly userId: string;
  readonly name: string;
  readonly color: string;
  readonly labelTextColor: "#ffffff" | "#000000";
  hasCursor: boolean;
  targetX: number;
  targetY: number;
  displayX: number;
  displayY: number;
  tool: number;
  selectionHash: number;
  lastActiveAt: number;
  lastStepAt: number;
}

export interface PresenceApplyResult {
  readonly joinedNames: readonly string[];
  readonly leftNames: readonly string[];
  readonly peersChanged: boolean;
  readonly visualsChanged: boolean;
}

export interface PresenceRenderSnapshot {
  readonly cursors: readonly RemoteCursorRenderItem[];
  readonly selections: readonly RemoteSelectionRenderItem[];
  readonly needsMoreFrames: boolean;
  readonly nextFadeDelayMs: number | null;
}

/**
 * Manages remote peers, interpolated cursor positions, 5 s idle fade,
 * crowded label visibility, and remote selection state.
 */
export class PresenceManager {
  private readonly peers = new Map<number, RemotePeerEntry>();

  getPeerCount(): number {
    return this.peers.size;
  }

  clear(): boolean {
    if (this.peers.size === 0) {
      return false;
    }
    this.peers.clear();
    return true;
  }

  /**
   * Return remote collaborators deduplicated by `userId` for the header `AvatarStack`.
   */
  getCollaborators(): readonly RemotePeerInfo[] {
    const byUser = new Map<string, RemotePeerInfo>();
    this.peers.forEach((peer) => {
      if (!byUser.has(peer.userId)) {
        byUser.set(peer.userId, {
          connId: peer.connId,
          userId: peer.userId,
          name: peer.name,
          color: peer.color,
        });
      }
    });
    return Array.from(byUser.values());
  }

  applyBatch(batch: PresenceBatch, now = Date.now()): PresenceApplyResult {
    const joinedNames: string[] = [];
    const leftNames: string[] = [];
    let peersChanged = false;
    let visualsChanged = false;

    for (const join of batch.joins) {
      const color = presenceColorForUser(join.userId);
      const labelTextColor = contrastLabelColor(color);
      const existing = this.peers.get(join.connId);
      if (existing === undefined) {
        this.peers.set(join.connId, {
          connId: join.connId,
          userId: join.userId,
          name: join.name,
          color,
          labelTextColor,
          hasCursor: false,
          targetX: 0,
          targetY: 0,
          displayX: 0,
          displayY: 0,
          tool: 0,
          selectionHash: 0,
          lastActiveAt: now,
          lastStepAt: now,
        });
        joinedNames.push(join.name);
        peersChanged = true;
      }
    }

    for (const connId of batch.leaves) {
      const removed = this.peers.get(connId);
      if (removed !== undefined) {
        this.peers.delete(connId);
        leftNames.push(removed.name);
        peersChanged = true;
        visualsChanged = true;
      }
    }

    for (const cursor of batch.cursors) {
      const peer = this.peers.get(cursor.connId);
      if (peer === undefined) {
        continue;
      }
      if (!Number.isFinite(cursor.x) || !Number.isFinite(cursor.y)) {
        continue;
      }
      const changed =
        !peer.hasCursor ||
        peer.targetX !== cursor.x ||
        peer.targetY !== cursor.y ||
        peer.tool !== cursor.tool ||
        peer.selectionHash !== cursor.selectionHash;

      if (!peer.hasCursor) {
        peer.hasCursor = true;
        peer.displayX = cursor.x;
        peer.displayY = cursor.y;
        peer.lastStepAt = now;
      }
      peer.targetX = cursor.x;
      peer.targetY = cursor.y;
      peer.tool = cursor.tool;
      peer.selectionHash = cursor.selectionHash;
      if (changed) {
        peer.lastActiveAt = now;
        visualsChanged = true;
      }
    }

    return { joinedNames, leftNames, peersChanged, visualsChanged };
  }

  /**
   * Advance cursor interpolation and fade state for the current frame.
   */
  stepAndCollectRenderState(
    now: number,
    reducedMotion: boolean,
    camera: Camera,
    hoverScreenPt: Point | null,
  ): PresenceRenderSnapshot {
    const cursors: RemoteCursorRenderItem[] = [];
    const selections: RemoteSelectionRenderItem[] = [];
    const crowded = this.peers.size > CROWDED_PEER_THRESHOLD;
    let needsMoreFrames = false;
    let nextFadeDelayMs: number | null = null;

    this.peers.forEach((peer) => {
      if (peer.selectionHash !== 0) {
        selections.push({
          connId: peer.connId,
          name: peer.name,
          color: peer.color,
          labelTextColor: peer.labelTextColor,
          objectHash: peer.selectionHash,
        });
      }

      if (!peer.hasCursor) {
        return;
      }

      const dt = Math.max(0, Math.min(200, now - peer.lastStepAt));
      peer.lastStepAt = now;

      if (reducedMotion || dt === 0) {
        if (reducedMotion) {
          peer.displayX = peer.targetX;
          peer.displayY = peer.targetY;
        }
      } else {
        const dx = peer.targetX - peer.displayX;
        const dy = peer.targetY - peer.displayY;
        if (Math.hypot(dx, dy) < 0.25) {
          peer.displayX = peer.targetX;
          peer.displayY = peer.targetY;
        } else {
          const alpha = 1 - Math.exp(-dt / INTERPOLATION_TAU_MS);
          peer.displayX += dx * alpha;
          peer.displayY += dy * alpha;
          needsMoreFrames = true;
        }
      }

      const ageMs = Math.max(0, now - peer.lastActiveAt);
      let opacity = 1;
      if (ageMs >= CURSOR_IDLE_FADE_MS) {
        if (reducedMotion) {
          opacity = 0;
        } else {
          const fadeElapsed = ageMs - CURSOR_IDLE_FADE_MS;
          if (fadeElapsed >= CURSOR_FADE_OUT_MS) {
            opacity = 0;
          } else {
            opacity = 1 - fadeElapsed / CURSOR_FADE_OUT_MS;
            needsMoreFrames = true;
          }
        }
      } else {
        const untilFade = CURSOR_IDLE_FADE_MS - ageMs;
        if (nextFadeDelayMs === null || untilFade < nextFadeDelayMs) {
          nextFadeDelayMs = untilFade;
        }
      }

      if (opacity <= 0.01) {
        return;
      }

      let showLabel = !crowded;
      if (crowded && hoverScreenPt !== null) {
        const screenPt = worldToScreen(camera, peer.displayX, peer.displayY);
        if (
          Math.hypot(screenPt.x - hoverScreenPt.x, screenPt.y - hoverScreenPt.y) <=
          CURSOR_HOVER_RADIUS_PX
        ) {
          showLabel = true;
        }
      }

      cursors.push({
        connId: peer.connId,
        userId: peer.userId,
        name: peer.name,
        color: peer.color,
        labelTextColor: peer.labelTextColor,
        x: peer.displayX,
        y: peer.displayY,
        tool: peer.tool,
        opacity,
        showLabel,
      });
    });

    return { cursors, selections, needsMoreFrames, nextFadeDelayMs };
  }
}

export interface LocalPresenceInput {
  readonly x: number;
  readonly y: number;
  readonly tool: number;
  readonly selectionHash: number;
}

/**
 * Leading + trailing throttler ensuring local cursor emissions never exceed 30 Hz.
 */
export class PresenceSendThrottler {
  private readonly minIntervalMs: number;
  private readonly emit: (msg: PresenceLocal) => void;
  private readonly nowFn: () => number;

  private seq = 0;
  private lastSentAt = -Infinity;
  private pending: LocalPresenceInput | null = null;
  private timer: ReturnType<typeof setTimeout> | null = null;
  private disposed = false;

  constructor(
    emit: (msg: PresenceLocal) => void,
    options?: { readonly minIntervalMs?: number; readonly now?: () => number },
  ) {
    this.emit = emit;
    this.minIntervalMs = Math.max(34, options?.minIntervalMs ?? CURSOR_SEND_INTERVAL_MS);
    this.nowFn = options?.now ?? (() => Date.now());
  }

  push(input: LocalPresenceInput): void {
    if (this.disposed || !Number.isFinite(input.x) || !Number.isFinite(input.y)) {
      return;
    }

    const now = this.nowFn();
    const elapsed = now - this.lastSentAt;

    if (elapsed >= this.minIntervalMs) {
      this.clearTimer();
      this.pending = null;
      this.sendNow(input, now);
      return;
    }

    this.pending = input;
    if (this.timer === null) {
      const waitMs = Math.max(1, this.minIntervalMs - elapsed);
      this.timer = setTimeout(() => {
        this.timer = null;
        if (this.disposed || this.pending === null) {
          return;
        }
        const next = this.pending;
        this.pending = null;
        this.sendNow(next, this.nowFn());
      }, waitMs);
    }
  }

  resetSequence(): void {
    this.clearTimer();
    this.pending = null;
    this.lastSentAt = -Infinity;
    this.seq = 0;
  }

  dispose(): void {
    this.disposed = true;
    this.clearTimer();
    this.pending = null;
  }

  private sendNow(input: LocalPresenceInput, now: number): void {
    this.lastSentAt = now;
    this.seq += 1;
    this.emit({
      clientSeq: this.seq,
      x: input.x,
      y: input.y,
      tool: input.tool,
      selectionHash: input.selectionHash,
    });
  }

  private clearTimer(): void {
    if (this.timer !== null) {
      clearTimeout(this.timer);
      this.timer = null;
    }
  }
}
