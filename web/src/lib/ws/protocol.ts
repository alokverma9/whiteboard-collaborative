import { z } from "zod";

/** Default maximum WebSocket message size in bytes (1 MiB, `docs/API_SPEC.md`). */
export const DEFAULT_MAX_FRAME_BYTES = 1024 * 1024;
export const MAX_PRESENCE_CURSORS = 256;
export const MAX_PRESENCE_JOINS = 256;
export const MAX_PRESENCE_LEAVES = 256;
export const MAX_PRESENCE_NAME_BYTES = 128;
export const MAX_PRESENCE_COLOR_BYTES = 32;
export const MAX_LIVE_STROKE_POINTS = 512;
export const MAX_LIVE_STROKE_COLOR_BYTES = 32;
export const MAX_CONTROL_JSON_BYTES = 4096;
export const MAX_CONTROL_DETAIL_CHARS = 1024;
export const MAX_CONTROL_ACK_BYTES = 256;

export const LIVE_STROKE_FLAG_START = 0x01;
export const LIVE_STROKE_FLAG_END = 0x02;
const LIVE_STROKE_VALID_MASK = LIVE_STROKE_FLAG_START | LIVE_STROKE_FLAG_END;

export const FrameType = {
  SyncStep1: 0x00,
  SyncStep2: 0x01,
  Update: 0x02,
  PresenceLocal: 0x10,
  PresenceBatch: 0x11,
  LiveStroke: 0x12,
  Control: 0x20,
  ControlAck: 0x21,
} as const;

export type FrameTypeCode = (typeof FrameType)[keyof typeof FrameType];

export const ControlCodeSchema = z.enum([
  "read_only",
  "limit_reached",
  "role_changed",
  "version_restored",
  "server_restarting",
]);
export type ControlCode = z.infer<typeof ControlCodeSchema>;

export const ControlMessageSchema = z
  .object({
    code: ControlCodeSchema,
    detail: z.string().max(MAX_CONTROL_DETAIL_CHARS),
  })
  .strict();
export type ControlMessage = z.infer<typeof ControlMessageSchema>;

export interface StrokeDelta {
  readonly dx: number;
  readonly dy: number;
}

export interface LiveStrokeStyle {
  readonly originX: number;
  readonly originY: number;
  readonly width: number;
  readonly color: string;
}

export interface LiveStrokeFrame {
  readonly strokeId: number;
  readonly flags: number;
  readonly points: readonly StrokeDelta[];
  readonly style: LiveStrokeStyle | null;
}

export interface PresenceLocal {
  readonly clientSeq: number;
  readonly x: number;
  readonly y: number;
  readonly tool: number;
  readonly selectionHash: number;
}

export interface PresenceCursor {
  readonly connId: number;
  readonly x: number;
  readonly y: number;
  readonly tool: number;
  readonly selectionHash: number;
}

export interface PresenceJoin {
  readonly connId: number;
  readonly userId: string;
  readonly name: string;
  readonly color: string;
}

export interface PresenceBatch {
  readonly cursors: readonly PresenceCursor[];
  readonly joins: readonly PresenceJoin[];
  readonly leaves: readonly number[];
}

export type DecodedFrame =
  | { readonly type: typeof FrameType.SyncStep1; readonly payload: Uint8Array }
  | { readonly type: typeof FrameType.SyncStep2; readonly payload: Uint8Array }
  | { readonly type: typeof FrameType.Update; readonly payload: Uint8Array }
  | { readonly type: typeof FrameType.PresenceBatch; readonly batch: PresenceBatch }
  | { readonly type: typeof FrameType.LiveStroke; readonly liveStroke: LiveStrokeFrame }
  | { readonly type: typeof FrameType.Control; readonly control: ControlMessage };

const textEncoder = new TextEncoder();
const textDecoder = new TextDecoder("utf-8", { fatal: true });

function formatUuidFromBytes(bytes: Uint8Array): string {
  const hex: string[] = [];
  for (let i = 0; i < 16; i += 1) {
    hex.push((bytes[i] ?? 0).toString(16).padStart(2, "0"));
  }
  return `${hex.slice(0, 4).join("")}-${hex.slice(4, 6).join("")}-${hex.slice(6, 8).join("")}-${hex.slice(8, 10).join("")}-${hex.slice(10, 16).join("")}`;
}

class BinaryReader {
  private readonly view: DataView;
  private offset = 0;

  constructor(private readonly buf: Uint8Array) {
    this.view = new DataView(buf.buffer, buf.byteOffset, buf.byteLength);
  }

  remaining(): number {
    return this.buf.byteLength - this.offset;
  }

  isEof(): boolean {
    return this.offset === this.buf.byteLength;
  }

  readU8(): number | null {
    if (this.offset + 1 > this.buf.byteLength) return null;
    const val = this.view.getUint8(this.offset);
    this.offset += 1;
    return val;
  }

  readU32(): number | null {
    if (this.offset + 4 > this.buf.byteLength) return null;
    const val = this.view.getUint32(this.offset, false);
    this.offset += 4;
    return val;
  }

  readI16(): number | null {
    if (this.offset + 2 > this.buf.byteLength) return null;
    const val = this.view.getInt16(this.offset, false);
    this.offset += 2;
    return val;
  }

  readFiniteF32(): number | null {
    if (this.offset + 4 > this.buf.byteLength) return null;
    const val = this.view.getFloat32(this.offset, false);
    this.offset += 4;
    return Number.isFinite(val) ? val : null;
  }

  readExact(len: number): Uint8Array | null {
    if (len < 0 || this.offset + len > this.buf.byteLength) return null;
    const slice = this.buf.subarray(this.offset, this.offset + len);
    this.offset += len;
    return slice;
  }

  /** Decode canonical unsigned LEB128 up to 64 bits. */
  readVarUint64(): bigint | null {
    let value = 0n;
    let shift = 0n;
    for (let step = 0; step < 10; step += 1) {
      const byte = this.readU8();
      if (byte === null) return null;
      const cont = (byte & 0x80) !== 0;
      const low = BigInt(byte & 0x7f);
      if (step > 0 && !cont && byte === 0) {
        return null;
      }
      if (step === 9 && (cont || low > 1n)) {
        return null;
      }
      value |= low << shift;
      if (!cont) {
        return value;
      }
      shift += 7n;
    }
    return null;
  }

  readBoundedCount(max: number): number | null {
    const raw = this.readVarUint64();
    if (raw === null || raw > BigInt(max)) {
      return null;
    }
    return Number(raw);
  }

  readBoundedString(maxBytes: number): string | null {
    const len = this.readBoundedCount(maxBytes);
    if (len === null) return null;
    const bytes = this.readExact(len);
    if (bytes === null) return null;
    try {
      return textDecoder.decode(bytes);
    } catch {
      return null;
    }
  }
}

function writeVarUint(val: number, out: number[]): void {
  let n = BigInt(Math.max(0, Math.trunc(val)));
  do {
    const byte = Number(n & 0x7fn);
    n >>= 7n;
    out.push(n === 0n ? byte : byte | 0x80);
  } while (n !== 0n);
}

function encodeRawYjsFrame(
  opcode: typeof FrameType.SyncStep1 | typeof FrameType.SyncStep2 | typeof FrameType.Update,
  payload: Uint8Array,
  maxFrameBytes = DEFAULT_MAX_FRAME_BYTES,
): Uint8Array<ArrayBuffer> | null {
  if (payload.byteLength === 0 || payload.byteLength + 1 > maxFrameBytes) {
    return null;
  }
  const out = new Uint8Array(1 + payload.byteLength);
  out[0] = opcode;
  out.set(payload, 1);
  return out;
}

export function encodeSyncStep1(
  stateVector: Uint8Array,
  maxFrameBytes = DEFAULT_MAX_FRAME_BYTES,
): Uint8Array<ArrayBuffer> | null {
  return encodeRawYjsFrame(FrameType.SyncStep1, stateVector, maxFrameBytes);
}

export function encodeSyncStep2(
  diff: Uint8Array,
  maxFrameBytes = DEFAULT_MAX_FRAME_BYTES,
): Uint8Array<ArrayBuffer> | null {
  return encodeRawYjsFrame(FrameType.SyncStep2, diff, maxFrameBytes);
}

export function encodeUpdate(
  update: Uint8Array,
  maxFrameBytes = DEFAULT_MAX_FRAME_BYTES,
): Uint8Array<ArrayBuffer> | null {
  return encodeRawYjsFrame(FrameType.Update, update, maxFrameBytes);
}

export function encodePresenceLocal(
  msg: PresenceLocal,
  maxFrameBytes = DEFAULT_MAX_FRAME_BYTES,
): Uint8Array<ArrayBuffer> | null {
  if (
    !Number.isSafeInteger(msg.clientSeq) ||
    msg.clientSeq < 0 ||
    !Number.isFinite(msg.x) ||
    !Number.isFinite(msg.y)
  ) {
    return null;
  }

  const seqBytes: number[] = [];
  writeVarUint(msg.clientSeq, seqBytes);
  const totalLen = 1 + seqBytes.length + 4 + 4 + 1 + 4;
  if (totalLen > maxFrameBytes) {
    return null;
  }

  const out = new Uint8Array(totalLen);
  const view = new DataView(out.buffer);
  out[0] = FrameType.PresenceLocal;
  out.set(seqBytes, 1);
  let offset = 1 + seqBytes.length;
  view.setFloat32(offset, msg.x, false);
  offset += 4;
  view.setFloat32(offset, msg.y, false);
  offset += 4;
  view.setUint8(offset, msg.tool & 0xff);
  offset += 1;
  view.setUint32(offset, msg.selectionHash >>> 0, false);
  return out;
}

export function encodeLiveStroke(
  frame: LiveStrokeFrame,
  maxFrameBytes = DEFAULT_MAX_FRAME_BYTES,
): Uint8Array<ArrayBuffer> | null {
  if ((frame.flags & ~LIVE_STROKE_VALID_MASK) !== 0) {
    return null;
  }
  if (frame.points.length > MAX_LIVE_STROKE_POINTS) {
    return null;
  }
  if (frame.points.length === 0 && (frame.flags & LIVE_STROKE_FLAG_END) === 0) {
    return null;
  }

  const varintBytes: number[] = [];
  writeVarUint(frame.points.length, varintBytes);

  let styleBytes: Uint8Array | null = null;
  if (frame.style !== null) {
    const { originX, originY, width, color } = frame.style;
    if (
      !Number.isFinite(originX) ||
      !Number.isFinite(originY) ||
      !Number.isFinite(width) ||
      width <= 0
    ) {
      return null;
    }
    const colorBytes = textEncoder.encode(color);
    if (colorBytes.byteLength > MAX_LIVE_STROKE_COLOR_BYTES) {
      return null;
    }
    const colorLenVarint: number[] = [];
    writeVarUint(colorBytes.byteLength, colorLenVarint);
    styleBytes = new Uint8Array(1 + 12 + colorLenVarint.length + colorBytes.byteLength);
    const sView = new DataView(styleBytes.buffer);
    sView.setUint8(0, 1);
    sView.setFloat32(1, originX, false);
    sView.setFloat32(5, originY, false);
    sView.setFloat32(9, width, false);
    styleBytes.set(colorLenVarint, 13);
    styleBytes.set(colorBytes, 13 + colorLenVarint.length);
  }

  const headerLen = 1 + 4 + 1 + varintBytes.length;
  const pointsLen = frame.points.length * 4;
  const styleLen = styleBytes !== null ? styleBytes.byteLength : 1;
  const totalLen = headerLen + pointsLen + styleLen;

  if (totalLen > maxFrameBytes) {
    return null;
  }

  const out = new Uint8Array(totalLen);
  const view = new DataView(out.buffer);
  out[0] = FrameType.LiveStroke;
  view.setUint32(1, frame.strokeId >>> 0, false);
  out[5] = frame.flags;
  out.set(varintBytes, 6);

  let offset = headerLen;
  for (const pt of frame.points) {
    const dx = Math.max(-32768, Math.min(32767, Math.trunc(pt.dx)));
    const dy = Math.max(-32768, Math.min(32767, Math.trunc(pt.dy)));
    view.setInt16(offset, dx, false);
    view.setInt16(offset + 2, dy, false);
    offset += 4;
  }

  if (styleBytes !== null) {
    out.set(styleBytes, offset);
  } else {
    out[offset] = 0;
  }

  return out;
}

function decodePresenceBatch(r: BinaryReader): PresenceBatch | null {
  const cursorCount = r.readBoundedCount(MAX_PRESENCE_CURSORS);
  if (cursorCount === null || r.remaining() < cursorCount * 17) return null;

  const cursors: PresenceCursor[] = [];
  for (let i = 0; i < cursorCount; i += 1) {
    const connId = r.readU32();
    const x = r.readFiniteF32();
    const y = r.readFiniteF32();
    const tool = r.readU8();
    const selectionHash = r.readU32();
    if (connId === null || x === null || y === null || tool === null || selectionHash === null) {
      return null;
    }
    cursors.push({ connId, x, y, tool, selectionHash });
  }

  const joinCount = r.readBoundedCount(MAX_PRESENCE_JOINS);
  if (joinCount === null || r.remaining() < joinCount * 22) return null;

  const joins: PresenceJoin[] = [];
  for (let i = 0; i < joinCount; i += 1) {
    const connId = r.readU32();
    const uuidBytes = r.readExact(16);
    const name = r.readBoundedString(MAX_PRESENCE_NAME_BYTES);
    const color = r.readBoundedString(MAX_PRESENCE_COLOR_BYTES);
    if (connId === null || uuidBytes === null || name === null || color === null) return null;
    joins.push({
      connId,
      userId: formatUuidFromBytes(uuidBytes),
      name,
      color,
    });
  }

  const leaveCount = r.readBoundedCount(MAX_PRESENCE_LEAVES);
  if (leaveCount === null || r.remaining() < leaveCount * 4) return null;

  const leaves: number[] = [];
  for (let i = 0; i < leaveCount; i += 1) {
    const connId = r.readU32();
    if (connId === null) return null;
    leaves.push(connId);
  }

  if (!r.isEof()) return null;
  return { cursors, joins, leaves };
}

function decodeLiveStroke(r: BinaryReader): LiveStrokeFrame | null {
  const strokeId = r.readU32();
  const flags = r.readU8();
  if (strokeId === null || flags === null || (flags & ~LIVE_STROKE_VALID_MASK) !== 0) {
    return null;
  }

  const pointCount = r.readBoundedCount(MAX_LIVE_STROKE_POINTS);
  if (pointCount === null) return null;
  if (pointCount === 0 && (flags & LIVE_STROKE_FLAG_END) === 0) return null;
  if (r.remaining() < pointCount * 4) return null;

  const points: StrokeDelta[] = [];
  for (let i = 0; i < pointCount; i += 1) {
    const dx = r.readI16();
    const dy = r.readI16();
    if (dx === null || dy === null) return null;
    points.push({ dx, dy });
  }

  const styleTag = r.readU8();
  let style: LiveStrokeStyle | null = null;
  if (styleTag === 1) {
    const originX = r.readFiniteF32();
    const originY = r.readFiniteF32();
    const width = r.readFiniteF32();
    const color = r.readBoundedString(MAX_LIVE_STROKE_COLOR_BYTES);
    if (originX === null || originY === null || width === null || width <= 0 || color === null) {
      return null;
    }
    style = { originX, originY, width, color };
  } else if (styleTag !== 0) {
    return null;
  }

  if (!r.isEof()) return null;
  return { strokeId, flags, points, style };
}

function decodeControl(payload: Uint8Array): ControlMessage | null {
  if (payload.byteLength === 0 || payload.byteLength > MAX_CONTROL_JSON_BYTES) {
    return null;
  }
  let rawText: string;
  try {
    rawText = textDecoder.decode(payload);
  } catch {
    return null;
  }
  let json: unknown;
  try {
    json = JSON.parse(rawText) as unknown;
  } catch {
    return null;
  }
  const parsed = ControlMessageSchema.safeParse(json);
  return parsed.success ? parsed.data : null;
}

/**
 * Decode an inbound WebSocket binary frame according to `docs/API_SPEC.md`.
 * Returns `null` for malformed, oversized, or unrecognized frames without throwing.
 */
export function decodeFrame(
  raw: Uint8Array,
  maxFrameBytes = DEFAULT_MAX_FRAME_BYTES,
): DecodedFrame | null {
  if (raw.byteLength === 0 || raw.byteLength > maxFrameBytes) {
    return null;
  }
  const opcode = raw[0];
  const payload = raw.subarray(1);

  switch (opcode) {
    case FrameType.SyncStep1:
      return payload.byteLength > 0 ? { type: FrameType.SyncStep1, payload } : null;
    case FrameType.SyncStep2:
      return payload.byteLength > 0 ? { type: FrameType.SyncStep2, payload } : null;
    case FrameType.Update:
      return payload.byteLength > 0 ? { type: FrameType.Update, payload } : null;
    case FrameType.PresenceBatch: {
      const batch = decodePresenceBatch(new BinaryReader(payload));
      return batch !== null ? { type: FrameType.PresenceBatch, batch } : null;
    }
    case FrameType.LiveStroke: {
      const liveStroke = decodeLiveStroke(new BinaryReader(payload));
      return liveStroke !== null ? { type: FrameType.LiveStroke, liveStroke } : null;
    }
    case FrameType.Control: {
      const control = decodeControl(payload);
      return control !== null ? { type: FrameType.Control, control } : null;
    }
    default:
      return null;
  }
}
