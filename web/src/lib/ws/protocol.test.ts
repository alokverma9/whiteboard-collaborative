import { describe, expect, it } from "vitest";
import {
  DEFAULT_MAX_FRAME_BYTES,
  FrameType,
  LIVE_STROKE_FLAG_END,
  LIVE_STROKE_FLAG_START,
  MAX_LIVE_STROKE_POINTS,
  decodeFrame,
  encodeLiveStroke,
  encodePresenceLocal,
  encodeSyncStep1,
  encodeSyncStep2,
  encodeUpdate,
} from "./protocol";

describe("ws binary protocol codec", () => {
  it("round-trips SYNC_STEP1, SYNC_STEP2, and UPDATE frames", () => {
    const payload = new Uint8Array([1, 2, 3, 4]);

    const s1 = encodeSyncStep1(payload);
    expect(s1).not.toBeNull();
    if (s1) {
      expect(s1[0]).toBe(FrameType.SyncStep1);
      expect(decodeFrame(s1)).toEqual({ type: FrameType.SyncStep1, payload });
    }

    const s2 = encodeSyncStep2(payload);
    expect(s2).not.toBeNull();
    if (s2) {
      expect(s2[0]).toBe(FrameType.SyncStep2);
      expect(decodeFrame(s2)).toEqual({ type: FrameType.SyncStep2, payload });
    }

    const upd = encodeUpdate(payload);
    expect(upd).not.toBeNull();
    if (upd) {
      expect(upd[0]).toBe(FrameType.Update);
      expect(decodeFrame(upd)).toEqual({ type: FrameType.Update, payload });
    }

    expect(encodeUpdate(new Uint8Array(0))).toBeNull();
    expect(encodeUpdate(new Uint8Array(100), 50)).toBeNull();
  });

  it("round-trips LIVE_STROKE start, continuation, and end frames", () => {
    const startFrame = encodeLiveStroke({
      strokeId: 0xdead_beef,
      flags: LIVE_STROKE_FLAG_START,
      points: [
        { dx: 0, dy: 0 },
        { dx: 12, dy: -8 },
      ],
      style: {
        originX: 125.5,
        originY: -40.25,
        width: 3.5,
        color: "#3e63dd",
      },
    });
    expect(startFrame).not.toBeNull();
    if (startFrame) {
      const decoded = decodeFrame(startFrame);
      expect(decoded).toEqual({
        type: FrameType.LiveStroke,
        liveStroke: {
          strokeId: 0xdead_beef,
          flags: LIVE_STROKE_FLAG_START,
          points: [
            { dx: 0, dy: 0 },
            { dx: 12, dy: -8 },
          ],
          style: {
            originX: 125.5,
            originY: -40.25,
            width: 3.5,
            color: "#3e63dd",
          },
        },
      });
    }

    const endFrame = encodeLiveStroke({
      strokeId: 0xdead_beef,
      flags: LIVE_STROKE_FLAG_END,
      points: [],
      style: null,
    });
    expect(endFrame).not.toBeNull();
    if (endFrame) {
      const decoded = decodeFrame(endFrame);
      expect(decoded).toEqual({
        type: FrameType.LiveStroke,
        liveStroke: {
          strokeId: 0xdead_beef,
          flags: LIVE_STROKE_FLAG_END,
          points: [],
          style: null,
        },
      });
    }
  });

  it("decodes CONTROL and PRESENCE_BATCH frames and rejects malformed frames safely", () => {
    const encoder = new TextEncoder();
    const ctrlBytes = encoder.encode(
      JSON.stringify({ code: "read_only", detail: "Viewer cannot write" }),
    );
    const ctrlFrame = new Uint8Array(1 + ctrlBytes.byteLength);
    ctrlFrame[0] = FrameType.Control;
    ctrlFrame.set(ctrlBytes, 1);

    expect(decodeFrame(ctrlFrame)).toEqual({
      type: FrameType.Control,
      control: { code: "read_only", detail: "Viewer cannot write" },
    });

    // Unknown control code or extra fields -> null (no throw)
    const badCtrl = encoder.encode(JSON.stringify({ code: "admin", detail: "x", extra: 1 }));
    const badCtrlFrame = new Uint8Array(1 + badCtrl.byteLength);
    badCtrlFrame[0] = FrameType.Control;
    badCtrlFrame.set(badCtrl, 1);
    expect(decodeFrame(badCtrlFrame)).toBeNull();

    // Empty / unknown opcode / oversized / truncated live stroke
    expect(decodeFrame(new Uint8Array(0))).toBeNull();
    expect(decodeFrame(new Uint8Array([0x99, 0x01]))).toBeNull();
    expect(decodeFrame(new Uint8Array(DEFAULT_MAX_FRAME_BYTES + 1))).toBeNull();
    expect(
      decodeFrame(new Uint8Array([FrameType.LiveStroke, 0, 0, 0, 1, 0x01, 0x00, 0x00])),
    ).toBeNull();

    // Oversized live stroke point count rejected on encode
    const tooManyPoints = Array.from({ length: MAX_LIVE_STROKE_POINTS + 1 }, () => ({
      dx: 1,
      dy: 1,
    }));
    expect(
      encodeLiveStroke({
        strokeId: 1,
        flags: 0,
        points: tooManyPoints,
        style: null,
      }),
    ).toBeNull();

    // Non-finite float rejected in live stroke style
    expect(
      encodeLiveStroke({
        strokeId: 1,
        flags: LIVE_STROKE_FLAG_START,
        points: [{ dx: 0, dy: 0 }],
        style: { originX: Number.NaN, originY: 0, width: 2, color: "#1b1c1f" },
      }),
    ).toBeNull();
  });

  it("decodes PRESENCE_BATCH binary payloads and round-trips PRESENCE_LOCAL", () => {
    const localFrame = encodePresenceLocal({
      clientSeq: 300,
      x: 120.5,
      y: -45.25,
      tool: 3,
      selectionHash: 0xdead_beef,
    });
    expect(localFrame).not.toBeNull();
    if (localFrame) {
      expect(localFrame[0]).toBe(FrameType.PresenceLocal);
      const view = new DataView(localFrame.buffer);
      // 1 byte opcode + 2 bytes varuint(300) = offset 3
      expect(localFrame[1]).toBe(0xac);
      expect(localFrame[2]).toBe(0x02);
      expect(view.getFloat32(3, false)).toBeCloseTo(120.5);
      expect(view.getFloat32(7, false)).toBeCloseTo(-45.25);
      expect(localFrame[11]).toBe(3);
      expect(view.getUint32(12, false)).toBe(0xdead_beef);
    }

    expect(
      encodePresenceLocal({
        clientSeq: 1,
        x: Number.NaN,
        y: 0,
        tool: 0,
        selectionHash: 0,
      }),
    ).toBeNull();
    expect(
      encodePresenceLocal({
        clientSeq: -1,
        x: 0,
        y: 0,
        tool: 0,
        selectionHash: 0,
      }),
    ).toBeNull();

    // 1 cursor, 1 join, 1 leave
    const nameBytes = new TextEncoder().encode("Ada");
    const colorBytes = new TextEncoder().encode("#3e63dd");
    const buf = new Uint8Array(
      1 + // opcode
        1 + // cursorCount = 1
        (4 + 4 + 4 + 1 + 4) + // cursor (including selectionHash)
        1 + // joinCount = 1
        (4 + 16 + 1 + nameBytes.length + 1 + colorBytes.length) + // join
        1 + // leaveCount = 1
        4, // leave
    );
    const view = new DataView(buf.buffer);
    let off = 0;
    buf[off++] = FrameType.PresenceBatch;
    buf[off++] = 1;
    view.setUint32(off, 7, false);
    off += 4;
    view.setFloat32(off, 100, false);
    off += 4;
    view.setFloat32(off, 200, false);
    off += 4;
    buf[off++] = 2;
    view.setUint32(off, 0x1234_5678, false);
    off += 4;
    buf[off++] = 1;
    view.setUint32(off, 8, false);
    off += 4;
    for (let i = 0; i < 16; i += 1) buf[off++] = i + 1;
    buf[off++] = nameBytes.length;
    buf.set(nameBytes, off);
    off += nameBytes.length;
    buf[off++] = colorBytes.length;
    buf.set(colorBytes, off);
    off += colorBytes.length;
    buf[off++] = 1;
    view.setUint32(off, 9, false);

    const decoded = decodeFrame(buf);
    expect(decoded).toEqual({
      type: FrameType.PresenceBatch,
      batch: {
        cursors: [{ connId: 7, x: 100, y: 200, tool: 2, selectionHash: 0x1234_5678 }],
        joins: [
          {
            connId: 8,
            userId: "01020304-0506-0708-090a-0b0c0d0e0f10",
            name: "Ada",
            color: "#3e63dd",
          },
        ],
        leaves: [9],
      },
    });
  });
});
