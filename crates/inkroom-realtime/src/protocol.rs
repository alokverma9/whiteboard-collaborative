//! Binary WebSocket frame codec (`0x00..0x21`) with strict bounds and typed errors.
//!
//! Wire format (`docs/API_SPEC.md`):
//! - Frame = `[type: u8][payload...]`
//! - Fixed-width numbers and floats are big-endian (network byte order).
//! - Variable-length unsigned integers (`varuint`) use canonical unsigned LEB128 (up to 64 bits).
//! - Maximum frame size defaults to 1 MiB (`WS_MAX_MESSAGE_BYTES`) and is enforced before parsing.

use std::fmt;

use bytes::{BufMut, Bytes, BytesMut};
use inkroom_core::ids::UserId;
use serde::{Deserialize, Serialize};
use thiserror::Error;
use uuid::Uuid;
use yrs::{StateVector, Update};

use crate::yjs_guard;

/// Default maximum WebSocket message size in bytes (1 MiB, `S-15`).
pub const DEFAULT_MAX_FRAME_BYTES: usize = 1024 * 1024;
/// Maximum number of cursor entries in one `PRESENCE_BATCH` frame.
pub const MAX_PRESENCE_CURSORS: usize = 256;
/// Maximum number of join entries in one `PRESENCE_BATCH` frame.
pub const MAX_PRESENCE_JOINS: usize = 256;
/// Maximum number of leave entries in one `PRESENCE_BATCH` frame.
pub const MAX_PRESENCE_LEAVES: usize = 256;
/// Maximum UTF-8 byte length for a participant display name in `PRESENCE_BATCH`.
pub const MAX_PRESENCE_NAME_BYTES: usize = 128;
/// Maximum UTF-8 byte length for a participant color string in `PRESENCE_BATCH`.
pub const MAX_PRESENCE_COLOR_BYTES: usize = 32;
/// Maximum delta points in a single `LIVE_STROKE` frame.
pub const MAX_LIVE_STROKE_POINTS: usize = 512;
/// Maximum UTF-8 byte length for a stroke color string in `LIVE_STROKE`.
pub const MAX_LIVE_STROKE_COLOR_BYTES: usize = 32;
/// Maximum JSON payload bytes for a `CONTROL` frame.
pub const MAX_CONTROL_JSON_BYTES: usize = 4096;
/// Maximum detail string length (Unicode scalar values) in a `CONTROL` frame.
pub const MAX_CONTROL_DETAIL_CHARS: usize = 1024;
/// Maximum reserved payload bytes for a `CONTROL_ACK` frame.
pub const MAX_CONTROL_ACK_BYTES: usize = 256;

/// Wire frame type opcodes (`docs/API_SPEC.md`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum FrameType {
    /// `0x00` — Yjs state vector (`SYNC_STEP1`).
    SyncStep1 = 0x00,
    /// `0x01` — Yjs state diff (`SYNC_STEP2`).
    SyncStep2 = 0x01,
    /// `0x02` — Incremental Yjs update V1 (`UPDATE`).
    Update = 0x02,
    /// `0x10` — Client-to-server ephemeral cursor/tool state (`PRESENCE_LOCAL`).
    PresenceLocal = 0x10,
    /// `0x11` — Server-to-client coalesced presence + joins/leaves (`PRESENCE_BATCH`).
    PresenceBatch = 0x11,
    /// `0x12` — Ephemeral live stroke deltas (`LIVE_STROKE`).
    LiveStroke = 0x12,
    /// `0x20` — Server-to-client JSON control notice (`CONTROL`).
    Control = 0x20,
    /// `0x21` — Client-to-server reserved control ack (`CONTROL_ACK`).
    ControlAck = 0x21,
}

impl FrameType {
    /// Parse a wire opcode byte into [`FrameType`].
    pub const fn from_u8(value: u8) -> Result<Self, CodecError> {
        match value {
            0x00 => Ok(Self::SyncStep1),
            0x01 => Ok(Self::SyncStep2),
            0x02 => Ok(Self::Update),
            0x10 => Ok(Self::PresenceLocal),
            0x11 => Ok(Self::PresenceBatch),
            0x12 => Ok(Self::LiveStroke),
            0x20 => Ok(Self::Control),
            0x21 => Ok(Self::ControlAck),
            other => Err(CodecError::UnknownFrameType(other)),
        }
    }

    /// Return the wire opcode byte.
    pub const fn as_u8(self) -> u8 {
        self as u8
    }
}

/// Typed errors produced when decoding or encoding WebSocket binary frames.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum CodecError {
    /// Received an empty binary frame (missing 1-byte frame type header).
    #[error("empty frame")]
    EmptyFrame,

    /// Frame exceeded the configured maximum byte length (`4413`).
    #[error("frame length {len} exceeds maximum {max} bytes")]
    FrameTooLarge {
        /// Actual frame byte length.
        len: usize,
        /// Configured maximum frame byte length.
        max: usize,
    },

    /// Unrecognized frame opcode byte.
    #[error("unknown frame type: 0x{0:02x}")]
    UnknownFrameType(u8),

    /// Expected non-empty payload for the frame type.
    #[error("empty payload for frame type 0x{0:02x}")]
    EmptyPayload(u8),

    /// Input buffer ended before the expected field could be read.
    #[error("unexpected end of frame")]
    UnexpectedEof,

    /// Trailing unparsed bytes remained at the end of a structured frame.
    #[error("trailing bytes ({0}) in structured frame")]
    TrailingBytes(usize),

    /// Variable-length integer exceeded 64 bits or used non-canonical encoding.
    #[error("malformed or overflowing varuint")]
    MalformedVarUint,

    /// A floating-point coordinate or stroke width was `NaN` or infinite.
    #[error("non-finite floating-point value")]
    NonFiniteFloat,

    /// A string or count field exceeded its protocol bound.
    #[error("{field} exceeds bound ({actual} > {max})")]
    BoundExceeded {
        /// Field or collection name.
        field: &'static str,
        /// Observed length/count.
        actual: usize,
        /// Configured upper bound.
        max: usize,
    },

    /// Invalid UTF-8 in a string field.
    #[error("invalid utf-8 in {0}")]
    InvalidUtf8(&'static str),

    /// Invalid bitflags or boolean tag byte.
    #[error("invalid flags byte: 0x{0:02x}")]
    InvalidFlags(u8),

    /// Invalid stroke width (must be finite and strictly positive).
    #[error("invalid stroke width")]
    InvalidStrokeWidth,

    /// Invalid JSON payload in a `CONTROL` frame.
    #[error("invalid control json payload")]
    InvalidControlJson,

    /// Invalid Yjs V1 state vector or update encoding.
    #[error("invalid yjs binary payload")]
    InvalidYjsPayload,
}

/// Bitflags on a [`LiveStrokeFrame`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct LiveStrokeFlags(u8);

impl LiveStrokeFlags {
    /// Start of a new ephemeral stroke.
    pub const START: u8 = 0x01;
    /// End of an ephemeral stroke.
    pub const END: u8 = 0x02;
    const VALID_MASK: u8 = Self::START | Self::END;

    /// Construct flags from raw bits, rejecting reserved bits.
    pub const fn from_bits(bits: u8) -> Result<Self, CodecError> {
        if bits & !Self::VALID_MASK != 0 {
            return Err(CodecError::InvalidFlags(bits));
        }
        Ok(Self(bits))
    }

    /// Construct empty flags (`0x00`, continuation segment).
    pub const fn empty() -> Self {
        Self(0)
    }

    /// Return the raw flag bits.
    pub const fn bits(self) -> u8 {
        self.0
    }

    /// Whether the `START` flag (`0x01`) is set.
    pub const fn is_start(self) -> bool {
        self.0 & Self::START != 0
    }

    /// Whether the `END` flag (`0x02`) is set.
    pub const fn is_end(self) -> bool {
        self.0 & Self::END != 0
    }
}

/// Client-to-server local presence update (`0x10 PRESENCE_LOCAL`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PresenceLocal {
    /// Client-monotonic sequence number.
    pub client_seq: u64,
    /// Canvas-space X coordinate (finite).
    pub x: f32,
    /// Canvas-space Y coordinate (finite).
    pub y: f32,
    /// Active tool identifier (`u8`).
    pub tool: u8,
    /// Hash of the active client selection.
    pub selection_hash: u32,
}

/// Single remote cursor entry inside a [`PresenceBatch`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PresenceCursor {
    /// Server-assigned ephemeral connection identifier.
    pub conn_id: u32,
    /// Canvas-space X coordinate (finite).
    pub x: f32,
    /// Canvas-space Y coordinate (finite).
    pub y: f32,
    /// Active tool identifier (`u8`).
    pub tool: u8,
    /// 32-bit FNV-1a hash of the primary selected object ID (`0` = empty selection).
    pub selection_hash: u32,
}

/// Participant join announcement inside a [`PresenceBatch`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PresenceJoin {
    /// Server-assigned ephemeral connection identifier.
    pub conn_id: u32,
    /// Authenticated Inkroom user identifier.
    pub user_id: UserId,
    /// Display name (bounded to [`MAX_PRESENCE_NAME_BYTES`]).
    pub name: String,
    /// Assigned cursor color token/hex (bounded to [`MAX_PRESENCE_COLOR_BYTES`]).
    pub color: String,
}

/// Server-to-client coalesced presence batch (`0x11 PRESENCE_BATCH`).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct PresenceBatch {
    /// Updated cursor positions for active peers.
    pub cursors: Vec<PresenceCursor>,
    /// Newly joined connections since the previous tick.
    pub joins: Vec<PresenceJoin>,
    /// Connection IDs that disconnected since the previous tick.
    pub leaves: Vec<u32>,
}

/// Quantized delta point in a [`LiveStrokeFrame`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StrokeDelta {
    /// Delta X in quantized canvas units.
    pub dx: i16,
    /// Delta Y in quantized canvas units.
    pub dy: i16,
}

/// Style and origin metadata carried on [`LiveStrokeFrame`] start segments.
#[derive(Debug, Clone, PartialEq)]
pub struct LiveStrokeStyle {
    /// Starting canvas-space X coordinate (finite).
    pub origin_x: f32,
    /// Starting canvas-space Y coordinate (finite).
    pub origin_y: f32,
    /// Stroke width in canvas units (finite, `> 0.0`).
    pub width: f32,
    /// Stroke CSS color string/token (bounded to [`MAX_LIVE_STROKE_COLOR_BYTES`]).
    pub color: String,
}

/// Ephemeral live-drawing stroke packet (`0x12 LIVE_STROKE`).
#[derive(Debug, Clone, PartialEq)]
pub struct LiveStrokeFrame {
    /// Client-scoped stroke identifier.
    pub stroke_id: u32,
    /// `START` / `END` flags.
    pub flags: LiveStrokeFlags,
    /// Quantized delta points (`<= MAX_LIVE_STROKE_POINTS`).
    pub points: Vec<StrokeDelta>,
    /// Optional stroke style/origin (sent on start segments).
    pub style: Option<LiveStrokeStyle>,
}

/// Machine-readable control code in [`ControlMessage`] (`0x20 CONTROL`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ControlCode {
    /// Viewer attempted to send an `UPDATE` frame.
    ReadOnly,
    /// Room document size or object count reached plan quota.
    LimitReached,
    /// Participant's board role changed while connected.
    RoleChanged,
    /// Board was restored to a previous version (`P14-04`).
    VersionRestored,
    /// Server is shutting down gracefully (`1012`).
    ServerRestarting,
}

/// Server-to-client control message payload (`0x20 CONTROL`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ControlMessage {
    /// Machine-readable control code.
    pub code: ControlCode,
    /// Human-safe explanatory detail.
    pub detail: String,
}

/// Decoded Inkroom WebSocket binary protocol frame.
#[derive(Debug, Clone, PartialEq)]
pub enum Frame {
    /// `0x00` — Yjs state vector V1 (`SYNC_STEP1`).
    SyncStep1(Bytes),
    /// `0x01` — Yjs update diff V1 (`SYNC_STEP2`).
    SyncStep2(Bytes),
    /// `0x02` — Incremental Yjs update V1 (`UPDATE`).
    Update(Bytes),
    /// `0x10` — Client local cursor/tool state (`PRESENCE_LOCAL`).
    PresenceLocal(PresenceLocal),
    /// `0x11` — Coalesced presence batch (`PRESENCE_BATCH`).
    PresenceBatch(PresenceBatch),
    /// `0x12` — Ephemeral live stroke segment (`LIVE_STROKE`).
    LiveStroke(LiveStrokeFrame),
    /// `0x20` — Server JSON control message (`CONTROL`).
    Control(ControlMessage),
    /// `0x21` — Client control acknowledgment (`CONTROL_ACK`).
    ControlAck(Bytes),
}

impl fmt::Display for FrameType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let name = match self {
            Self::SyncStep1 => "SYNC_STEP1",
            Self::SyncStep2 => "SYNC_STEP2",
            Self::Update => "UPDATE",
            Self::PresenceLocal => "PRESENCE_LOCAL",
            Self::PresenceBatch => "PRESENCE_BATCH",
            Self::LiveStroke => "LIVE_STROKE",
            Self::Control => "CONTROL",
            Self::ControlAck => "CONTROL_ACK",
        };
        f.write_str(name)
    }
}

impl Frame {
    /// Return the [`FrameType`] opcode of this frame.
    pub const fn frame_type(&self) -> FrameType {
        match self {
            Self::SyncStep1(_) => FrameType::SyncStep1,
            Self::SyncStep2(_) => FrameType::SyncStep2,
            Self::Update(_) => FrameType::Update,
            Self::PresenceLocal(_) => FrameType::PresenceLocal,
            Self::PresenceBatch(_) => FrameType::PresenceBatch,
            Self::LiveStroke(_) => FrameType::LiveStroke,
            Self::Control(_) => FrameType::Control,
            Self::ControlAck(_) => FrameType::ControlAck,
        }
    }

    /// Decode a binary WebSocket message into a validated [`Frame`].
    ///
    /// Zero-copy `Bytes::slice` is used for `SYNC_STEP1`, `SYNC_STEP2`, `UPDATE`,
    /// and `CONTROL_ACK` payloads.
    pub fn decode(raw: &Bytes, max_frame_bytes: usize) -> Result<Self, CodecError> {
        if raw.is_empty() {
            return Err(CodecError::EmptyFrame);
        }
        if raw.len() > max_frame_bytes {
            return Err(CodecError::FrameTooLarge {
                len: raw.len(),
                max: max_frame_bytes,
            });
        }

        let (&opcode, rest) = raw.split_first().ok_or(CodecError::EmptyFrame)?;
        let frame_type = FrameType::from_u8(opcode)?;
        let payload = raw.slice(1..);

        match frame_type {
            FrameType::SyncStep1 => {
                if payload.is_empty() {
                    return Err(CodecError::EmptyPayload(opcode));
                }
                Ok(Self::SyncStep1(payload))
            }
            FrameType::SyncStep2 => {
                if payload.is_empty() {
                    return Err(CodecError::EmptyPayload(opcode));
                }
                Ok(Self::SyncStep2(payload))
            }
            FrameType::Update => {
                if payload.is_empty() {
                    return Err(CodecError::EmptyPayload(opcode));
                }
                Ok(Self::Update(payload))
            }
            FrameType::PresenceLocal => {
                let mut r = SliceReader::new(rest);
                let msg = decode_presence_local(&mut r)?;
                r.finish()?;
                Ok(Self::PresenceLocal(msg))
            }
            FrameType::PresenceBatch => {
                let mut r = SliceReader::new(rest);
                let msg = decode_presence_batch(&mut r)?;
                r.finish()?;
                Ok(Self::PresenceBatch(msg))
            }
            FrameType::LiveStroke => {
                let mut r = SliceReader::new(rest);
                let msg = decode_live_stroke(&mut r)?;
                r.finish()?;
                Ok(Self::LiveStroke(msg))
            }
            FrameType::Control => {
                let msg = decode_control(rest)?;
                Ok(Self::Control(msg))
            }
            FrameType::ControlAck => {
                if payload.len() > MAX_CONTROL_ACK_BYTES {
                    return Err(CodecError::BoundExceeded {
                        field: "control_ack",
                        actual: payload.len(),
                        max: MAX_CONTROL_ACK_BYTES,
                    });
                }
                Ok(Self::ControlAck(payload))
            }
        }
    }

    /// Encode this frame into a wire-ready [`Bytes`] buffer within `max_frame_bytes`.
    pub fn encode(&self, max_frame_bytes: usize) -> Result<Bytes, CodecError> {
        let mut out = BytesMut::new();
        self.encode_into(&mut out, max_frame_bytes)?;
        Ok(out.freeze())
    }

    /// Encode this frame into an existing [`BytesMut`] buffer.
    pub fn encode_into(
        &self,
        out: &mut BytesMut,
        max_frame_bytes: usize,
    ) -> Result<(), CodecError> {
        let start_len = out.len();
        out.put_u8(self.frame_type().as_u8());

        match self {
            Self::SyncStep1(payload) | Self::SyncStep2(payload) | Self::Update(payload) => {
                if payload.is_empty() {
                    return Err(CodecError::EmptyPayload(self.frame_type().as_u8()));
                }
                out.extend_from_slice(payload);
            }
            Self::PresenceLocal(msg) => encode_presence_local(msg, out)?,
            Self::PresenceBatch(msg) => encode_presence_batch(msg, out)?,
            Self::LiveStroke(msg) => encode_live_stroke(msg, out)?,
            Self::Control(msg) => encode_control(msg, out)?,
            Self::ControlAck(payload) => {
                if payload.len() > MAX_CONTROL_ACK_BYTES {
                    return Err(CodecError::BoundExceeded {
                        field: "control_ack",
                        actual: payload.len(),
                        max: MAX_CONTROL_ACK_BYTES,
                    });
                }
                out.extend_from_slice(payload);
            }
        }

        let written = out.len().saturating_sub(start_len);
        if written > max_frame_bytes {
            out.truncate(start_len);
            return Err(CodecError::FrameTooLarge {
                len: written,
                max: max_frame_bytes,
            });
        }
        Ok(())
    }
}

/// Validate and decode a raw Yjs V1 state vector payload.
pub fn decode_yjs_state_vector(payload: &[u8]) -> Result<StateVector, CodecError> {
    yjs_guard::decode_yjs_state_vector(payload)
}

/// Validate and decode a raw Yjs V1 update payload.
pub fn decode_yjs_update(payload: &[u8]) -> Result<Update, CodecError> {
    yjs_guard::decode_yjs_update(payload)
}

/// Wrap a raw Yjs V1 state vector or update payload with a 1-byte frame opcode using zero-copy
/// `BytesMut` allocation.
pub fn encode_raw_yjs_frame(frame_type: FrameType, payload: &[u8]) -> Bytes {
    let mut buf = BytesMut::with_capacity(1 + payload.len());
    buf.put_u8(frame_type.as_u8());
    buf.extend_from_slice(payload);
    buf.freeze()
}

/// Encode a borrowed [`PresenceBatch`] directly into a reusable [`BytesMut`] buffer.
pub fn encode_presence_batch_into(
    batch: &PresenceBatch,
    out: &mut BytesMut,
    max_frame_bytes: usize,
) -> Result<(), CodecError> {
    let start_len = out.len();
    out.put_u8(FrameType::PresenceBatch.as_u8());
    encode_presence_batch(batch, out)?;
    let written = out.len().saturating_sub(start_len);
    if written > max_frame_bytes {
        out.truncate(start_len);
        return Err(CodecError::FrameTooLarge {
            len: written,
            max: max_frame_bytes,
        });
    }
    Ok(())
}

struct SliceReader<'a> {
    buf: &'a [u8],
}

impl<'a> SliceReader<'a> {
    const fn new(buf: &'a [u8]) -> Self {
        Self { buf }
    }

    const fn remaining(&self) -> usize {
        self.buf.len()
    }

    fn finish(self) -> Result<(), CodecError> {
        if self.buf.is_empty() {
            Ok(())
        } else {
            Err(CodecError::TrailingBytes(self.buf.len()))
        }
    }

    fn read_u8(&mut self) -> Result<u8, CodecError> {
        let (&first, rest) = self.buf.split_first().ok_or(CodecError::UnexpectedEof)?;
        self.buf = rest;
        Ok(first)
    }

    fn read_exact(&mut self, len: usize) -> Result<&'a [u8], CodecError> {
        let (head, tail) = self
            .buf
            .split_at_checked(len)
            .ok_or(CodecError::UnexpectedEof)?;
        self.buf = tail;
        Ok(head)
    }

    fn read_u32(&mut self) -> Result<u32, CodecError> {
        let bytes = self.read_exact(4)?;
        let arr: [u8; 4] = bytes.try_into().map_err(|_| CodecError::UnexpectedEof)?;
        Ok(u32::from_be_bytes(arr))
    }

    fn read_i16(&mut self) -> Result<i16, CodecError> {
        let bytes = self.read_exact(2)?;
        let arr: [u8; 2] = bytes.try_into().map_err(|_| CodecError::UnexpectedEof)?;
        Ok(i16::from_be_bytes(arr))
    }

    fn read_f32_finite(&mut self) -> Result<f32, CodecError> {
        let bytes = self.read_exact(4)?;
        let arr: [u8; 4] = bytes.try_into().map_err(|_| CodecError::UnexpectedEof)?;
        let val = f32::from_be_bytes(arr);
        if !val.is_finite() {
            return Err(CodecError::NonFiniteFloat);
        }
        Ok(val)
    }

    fn read_varuint(&mut self) -> Result<u64, CodecError> {
        let mut value: u64 = 0;
        let mut shift: u32 = 0;
        for step in 0..10 {
            let byte = self.read_u8()?;
            let cont = byte & 0x80 != 0;
            let low = u64::from(byte & 0x7F);
            // Reject non-canonical trailing zero chunk and 64-bit overflow on 10th byte.
            if step > 0 && !cont && byte == 0 {
                return Err(CodecError::MalformedVarUint);
            }
            if step == 9 && (cont || low > 1) {
                return Err(CodecError::MalformedVarUint);
            }
            value |= low << shift;
            if !cont {
                return Ok(value);
            }
            shift += 7;
        }
        Err(CodecError::MalformedVarUint)
    }

    fn read_bounded_count(&mut self, field: &'static str, max: usize) -> Result<usize, CodecError> {
        let raw = self.read_varuint()?;
        let count = usize::try_from(raw).map_err(|_| CodecError::BoundExceeded {
            field,
            actual: usize::MAX,
            max,
        })?;
        if count > max {
            return Err(CodecError::BoundExceeded {
                field,
                actual: count,
                max,
            });
        }
        Ok(count)
    }

    fn read_bounded_string(
        &mut self,
        field: &'static str,
        max: usize,
    ) -> Result<String, CodecError> {
        let len = self.read_bounded_count(field, max)?;
        let bytes = self.read_exact(len)?;
        let text = std::str::from_utf8(bytes).map_err(|_| CodecError::InvalidUtf8(field))?;
        Ok(text.to_owned())
    }
}

fn write_varuint(mut val: u64, out: &mut BytesMut) {
    loop {
        let byte = (val & 0x7F) as u8;
        val >>= 7;
        if val == 0 {
            out.put_u8(byte);
            break;
        }
        out.put_u8(byte | 0x80);
    }
}

fn write_bounded_string(
    text: &str,
    field: &'static str,
    max: usize,
    out: &mut BytesMut,
) -> Result<(), CodecError> {
    if text.len() > max {
        return Err(CodecError::BoundExceeded {
            field,
            actual: text.len(),
            max,
        });
    }
    write_varuint(text.len() as u64, out);
    out.extend_from_slice(text.as_bytes());
    Ok(())
}

fn decode_presence_local(r: &mut SliceReader<'_>) -> Result<PresenceLocal, CodecError> {
    let client_seq = r.read_varuint()?;
    let x = r.read_f32_finite()?;
    let y = r.read_f32_finite()?;
    let tool = r.read_u8()?;
    let selection_hash = r.read_u32()?;
    Ok(PresenceLocal {
        client_seq,
        x,
        y,
        tool,
        selection_hash,
    })
}

fn encode_presence_local(msg: &PresenceLocal, out: &mut BytesMut) -> Result<(), CodecError> {
    if !msg.x.is_finite() || !msg.y.is_finite() {
        return Err(CodecError::NonFiniteFloat);
    }
    write_varuint(msg.client_seq, out);
    out.put_f32(msg.x);
    out.put_f32(msg.y);
    out.put_u8(msg.tool);
    out.put_u32(msg.selection_hash);
    Ok(())
}

fn decode_presence_batch(r: &mut SliceReader<'_>) -> Result<PresenceBatch, CodecError> {
    const CURSOR_WIRE_BYTES: usize = 4 + 4 + 4 + 1 + 4;
    const JOIN_MIN_WIRE_BYTES: usize = 4 + 16 + 1 + 1;
    const LEAVE_WIRE_BYTES: usize = 4;

    let cursor_count = r.read_bounded_count("presence.cursors", MAX_PRESENCE_CURSORS)?;
    if r.remaining() < cursor_count.saturating_mul(CURSOR_WIRE_BYTES) {
        return Err(CodecError::UnexpectedEof);
    }
    let mut cursors = Vec::with_capacity(cursor_count);
    for _ in 0..cursor_count {
        let conn_id = r.read_u32()?;
        let x = r.read_f32_finite()?;
        let y = r.read_f32_finite()?;
        let tool = r.read_u8()?;
        let selection_hash = r.read_u32()?;
        cursors.push(PresenceCursor {
            conn_id,
            x,
            y,
            tool,
            selection_hash,
        });
    }

    let join_count = r.read_bounded_count("presence.joins", MAX_PRESENCE_JOINS)?;
    if r.remaining() < join_count.saturating_mul(JOIN_MIN_WIRE_BYTES) {
        return Err(CodecError::UnexpectedEof);
    }
    let mut joins = Vec::with_capacity(join_count);
    for _ in 0..join_count {
        let conn_id = r.read_u32()?;
        let uuid_bytes = r.read_exact(16)?;
        let uuid_arr: [u8; 16] = uuid_bytes
            .try_into()
            .map_err(|_| CodecError::UnexpectedEof)?;
        let user_id = UserId::from_uuid(Uuid::from_bytes(uuid_arr));
        let name = r.read_bounded_string("presence.name", MAX_PRESENCE_NAME_BYTES)?;
        let color = r.read_bounded_string("presence.color", MAX_PRESENCE_COLOR_BYTES)?;
        joins.push(PresenceJoin {
            conn_id,
            user_id,
            name,
            color,
        });
    }

    let leave_count = r.read_bounded_count("presence.leaves", MAX_PRESENCE_LEAVES)?;
    if r.remaining() < leave_count.saturating_mul(LEAVE_WIRE_BYTES) {
        return Err(CodecError::UnexpectedEof);
    }
    let mut leaves = Vec::with_capacity(leave_count);
    for _ in 0..leave_count {
        leaves.push(r.read_u32()?);
    }

    Ok(PresenceBatch {
        cursors,
        joins,
        leaves,
    })
}

fn encode_presence_batch(msg: &PresenceBatch, out: &mut BytesMut) -> Result<(), CodecError> {
    if msg.cursors.len() > MAX_PRESENCE_CURSORS {
        return Err(CodecError::BoundExceeded {
            field: "presence.cursors",
            actual: msg.cursors.len(),
            max: MAX_PRESENCE_CURSORS,
        });
    }
    if msg.joins.len() > MAX_PRESENCE_JOINS {
        return Err(CodecError::BoundExceeded {
            field: "presence.joins",
            actual: msg.joins.len(),
            max: MAX_PRESENCE_JOINS,
        });
    }
    if msg.leaves.len() > MAX_PRESENCE_LEAVES {
        return Err(CodecError::BoundExceeded {
            field: "presence.leaves",
            actual: msg.leaves.len(),
            max: MAX_PRESENCE_LEAVES,
        });
    }

    write_varuint(msg.cursors.len() as u64, out);
    for c in &msg.cursors {
        if !c.x.is_finite() || !c.y.is_finite() {
            return Err(CodecError::NonFiniteFloat);
        }
        out.put_u32(c.conn_id);
        out.put_f32(c.x);
        out.put_f32(c.y);
        out.put_u8(c.tool);
        out.put_u32(c.selection_hash);
    }

    write_varuint(msg.joins.len() as u64, out);
    for j in &msg.joins {
        out.put_u32(j.conn_id);
        out.extend_from_slice(j.user_id.as_uuid().as_bytes());
        write_bounded_string(&j.name, "presence.name", MAX_PRESENCE_NAME_BYTES, out)?;
        write_bounded_string(&j.color, "presence.color", MAX_PRESENCE_COLOR_BYTES, out)?;
    }

    write_varuint(msg.leaves.len() as u64, out);
    for &conn_id in &msg.leaves {
        out.put_u32(conn_id);
    }
    Ok(())
}

fn decode_live_stroke(r: &mut SliceReader<'_>) -> Result<LiveStrokeFrame, CodecError> {
    const DELTA_WIRE_BYTES: usize = 4;

    let stroke_id = r.read_u32()?;
    let flags = LiveStrokeFlags::from_bits(r.read_u8()?)?;
    let point_count = r.read_bounded_count("live_stroke.points", MAX_LIVE_STROKE_POINTS)?;
    if point_count == 0 && !flags.is_end() {
        return Err(CodecError::EmptyPayload(FrameType::LiveStroke.as_u8()));
    }
    if r.remaining() < point_count.saturating_mul(DELTA_WIRE_BYTES) {
        return Err(CodecError::UnexpectedEof);
    }
    let mut points = Vec::with_capacity(point_count);
    for _ in 0..point_count {
        let dx = r.read_i16()?;
        let dy = r.read_i16()?;
        points.push(StrokeDelta { dx, dy });
    }

    let style_tag = r.read_u8()?;
    let style = match style_tag {
        0 => None,
        1 => {
            let origin_x = r.read_f32_finite()?;
            let origin_y = r.read_f32_finite()?;
            let width = r.read_f32_finite()?;
            if width <= 0.0 {
                return Err(CodecError::InvalidStrokeWidth);
            }
            let color = r.read_bounded_string("live_stroke.color", MAX_LIVE_STROKE_COLOR_BYTES)?;
            Some(LiveStrokeStyle {
                origin_x,
                origin_y,
                width,
                color,
            })
        }
        other => return Err(CodecError::InvalidFlags(other)),
    };

    Ok(LiveStrokeFrame {
        stroke_id,
        flags,
        points,
        style,
    })
}

fn encode_live_stroke(msg: &LiveStrokeFrame, out: &mut BytesMut) -> Result<(), CodecError> {
    if msg.points.len() > MAX_LIVE_STROKE_POINTS {
        return Err(CodecError::BoundExceeded {
            field: "live_stroke.points",
            actual: msg.points.len(),
            max: MAX_LIVE_STROKE_POINTS,
        });
    }
    if msg.points.is_empty() && !msg.flags.is_end() {
        return Err(CodecError::EmptyPayload(FrameType::LiveStroke.as_u8()));
    }

    out.put_u32(msg.stroke_id);
    out.put_u8(msg.flags.bits());
    write_varuint(msg.points.len() as u64, out);
    for p in &msg.points {
        out.put_i16(p.dx);
        out.put_i16(p.dy);
    }

    match &msg.style {
        None => out.put_u8(0),
        Some(style) => {
            if !style.origin_x.is_finite()
                || !style.origin_y.is_finite()
                || !style.width.is_finite()
            {
                return Err(CodecError::NonFiniteFloat);
            }
            if style.width <= 0.0 {
                return Err(CodecError::InvalidStrokeWidth);
            }
            out.put_u8(1);
            out.put_f32(style.origin_x);
            out.put_f32(style.origin_y);
            out.put_f32(style.width);
            write_bounded_string(
                &style.color,
                "live_stroke.color",
                MAX_LIVE_STROKE_COLOR_BYTES,
                out,
            )?;
        }
    }
    Ok(())
}

fn decode_control(payload: &[u8]) -> Result<ControlMessage, CodecError> {
    if payload.is_empty() {
        return Err(CodecError::EmptyPayload(FrameType::Control.as_u8()));
    }
    if payload.len() > MAX_CONTROL_JSON_BYTES {
        return Err(CodecError::BoundExceeded {
            field: "control.json",
            actual: payload.len(),
            max: MAX_CONTROL_JSON_BYTES,
        });
    }
    let msg: ControlMessage =
        serde_json::from_slice(payload).map_err(|_| CodecError::InvalidControlJson)?;
    let detail_chars = msg.detail.chars().count();
    if detail_chars > MAX_CONTROL_DETAIL_CHARS {
        return Err(CodecError::BoundExceeded {
            field: "control.detail",
            actual: detail_chars,
            max: MAX_CONTROL_DETAIL_CHARS,
        });
    }
    Ok(msg)
}

fn encode_control(msg: &ControlMessage, out: &mut BytesMut) -> Result<(), CodecError> {
    let detail_chars = msg.detail.chars().count();
    if detail_chars > MAX_CONTROL_DETAIL_CHARS {
        return Err(CodecError::BoundExceeded {
            field: "control.detail",
            actual: detail_chars,
            max: MAX_CONTROL_DETAIL_CHARS,
        });
    }
    let json = serde_json::to_vec(msg).map_err(|_| CodecError::InvalidControlJson)?;
    if json.len() > MAX_CONTROL_JSON_BYTES {
        return Err(CodecError::BoundExceeded {
            field: "control.json",
            actual: json.len(),
            max: MAX_CONTROL_JSON_BYTES,
        });
    }
    out.extend_from_slice(&json);
    Ok(())
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use super::*;
    use proptest::prelude::*;

    #[test]
    fn rejects_empty_oversized_and_unknown_frames() {
        assert_eq!(
            Frame::decode(&Bytes::new(), DEFAULT_MAX_FRAME_BYTES),
            Err(CodecError::EmptyFrame)
        );
        assert_eq!(
            Frame::decode(&Bytes::from_static(&[0x00, 0x01, 0x02]), 2),
            Err(CodecError::FrameTooLarge { len: 3, max: 2 })
        );
        assert_eq!(
            Frame::decode(&Bytes::from_static(&[0x99, 0x01]), DEFAULT_MAX_FRAME_BYTES),
            Err(CodecError::UnknownFrameType(0x99))
        );
        assert_eq!(
            Frame::decode(&Bytes::from_static(&[0x02]), DEFAULT_MAX_FRAME_BYTES),
            Err(CodecError::EmptyPayload(0x02))
        );
    }

    #[test]
    fn rejects_non_finite_floats_trailing_bytes_and_overlong_varuint() {
        // PRESENCE_LOCAL with NaN x
        let mut bad_nan = BytesMut::new();
        bad_nan.put_u8(FrameType::PresenceLocal.as_u8());
        bad_nan.put_u8(1); // client_seq
        bad_nan.put_f32(f32::NAN);
        bad_nan.put_f32(10.0);
        bad_nan.put_u8(1);
        bad_nan.put_u32(42);
        assert_eq!(
            Frame::decode(&bad_nan.freeze(), DEFAULT_MAX_FRAME_BYTES),
            Err(CodecError::NonFiniteFloat)
        );

        // Trailing byte on PRESENCE_LOCAL
        let mut trailing = BytesMut::new();
        trailing.put_u8(FrameType::PresenceLocal.as_u8());
        trailing.put_u8(1);
        trailing.put_f32(1.0);
        trailing.put_f32(2.0);
        trailing.put_u8(0);
        trailing.put_u32(0);
        trailing.put_u8(0xAA);
        assert_eq!(
            Frame::decode(&trailing.freeze(), DEFAULT_MAX_FRAME_BYTES),
            Err(CodecError::TrailingBytes(1))
        );

        // Overlong varuint [0x80, 0x00]
        let mut overlong = BytesMut::new();
        overlong.put_u8(FrameType::PresenceLocal.as_u8());
        overlong.extend_from_slice(&[0x80, 0x00]);
        overlong.put_f32(1.0);
        overlong.put_f32(2.0);
        overlong.put_u8(0);
        overlong.put_u32(0);
        assert_eq!(
            Frame::decode(&overlong.freeze(), DEFAULT_MAX_FRAME_BYTES),
            Err(CodecError::MalformedVarUint)
        );
    }

    #[test]
    fn rejects_control_json_unknown_fields_and_oversized_counts() {
        let raw = Bytes::from_static(br#" {"code":"read_only","detail":"no","extra":1}"#);
        let mut frame = BytesMut::new();
        frame.put_u8(FrameType::Control.as_u8());
        frame.extend_from_slice(&raw);
        assert_eq!(
            Frame::decode(&frame.freeze(), DEFAULT_MAX_FRAME_BYTES),
            Err(CodecError::InvalidControlJson)
        );

        // Cursor count = 300 > MAX_PRESENCE_CURSORS (256)
        let mut big = BytesMut::new();
        big.put_u8(FrameType::PresenceBatch.as_u8());
        write_varuint(300, &mut big);
        assert_eq!(
            Frame::decode(&big.freeze(), DEFAULT_MAX_FRAME_BYTES),
            Err(CodecError::BoundExceeded {
                field: "presence.cursors",
                actual: 300,
                max: MAX_PRESENCE_CURSORS,
            })
        );
    }

    #[test]
    fn yjs_decode_helpers_reject_corrupt_data_without_panicking() {
        assert!(decode_yjs_state_vector(&[]).is_err());
        assert!(decode_yjs_update(&[]).is_err());
        assert!(decode_yjs_state_vector(&[0xFF, 0xFF, 0xFF]).is_err());
        assert!(decode_yjs_update(&[0xFF, 0xFF, 0xFF]).is_err());
    }

    fn finite_f32() -> impl Strategy<Value = f32> {
        prop::num::f32::NORMAL | prop::num::f32::SUBNORMAL | prop::num::f32::ZERO
    }

    fn arb_presence_batch() -> impl Strategy<Value = Frame> {
        let cursor = (
            any::<u32>(),
            finite_f32(),
            finite_f32(),
            any::<u8>(),
            any::<u32>(),
        )
            .prop_map(|(conn_id, x, y, tool, selection_hash)| PresenceCursor {
                conn_id,
                x,
                y,
                tool,
                selection_hash,
            });
        let join = (
            any::<u32>(),
            any::<[u8; 16]>(),
            "[a-zA-Z0-9 ]{0,24}",
            "#[0-9a-f]{6}",
        )
            .prop_map(|(conn_id, uid, name, color)| PresenceJoin {
                conn_id,
                user_id: UserId::from_uuid(Uuid::from_bytes(uid)),
                name,
                color,
            });
        (
            prop::collection::vec(cursor, 0..16),
            prop::collection::vec(join, 0..8),
            prop::collection::vec(any::<u32>(), 0..16),
        )
            .prop_map(|(cursors, joins, leaves)| {
                Frame::PresenceBatch(PresenceBatch {
                    cursors,
                    joins,
                    leaves,
                })
            })
    }

    fn arb_live_stroke() -> impl Strategy<Value = Frame> {
        let delta = (any::<i16>(), any::<i16>()).prop_map(|(dx, dy)| StrokeDelta { dx, dy });
        let style = prop::option::of((
            finite_f32(),
            finite_f32(),
            0.5_f32..64.0_f32,
            "#[0-9a-f]{6}".prop_map(String::from),
        ))
        .prop_map(|opt| {
            opt.map(|(origin_x, origin_y, width, color)| LiveStrokeStyle {
                origin_x,
                origin_y,
                width,
                color,
            })
        });
        (
            any::<u32>(),
            0_u8..=3_u8,
            prop::collection::vec(delta, 1..32),
            style,
        )
            .prop_map(|(stroke_id, bits, points, style)| {
                Frame::LiveStroke(LiveStrokeFrame {
                    stroke_id,
                    flags: LiveStrokeFlags::from_bits(bits).unwrap(),
                    points,
                    style,
                })
            })
    }

    fn arb_frame() -> impl Strategy<Value = Frame> {
        let sync1 = prop::collection::vec(any::<u8>(), 1..128)
            .prop_map(|v| Frame::SyncStep1(Bytes::from(v)));
        let sync2 = prop::collection::vec(any::<u8>(), 1..128)
            .prop_map(|v| Frame::SyncStep2(Bytes::from(v)));
        let update =
            prop::collection::vec(any::<u8>(), 1..256).prop_map(|v| Frame::Update(Bytes::from(v)));

        let presence_local = (
            any::<u64>(),
            finite_f32(),
            finite_f32(),
            any::<u8>(),
            any::<u32>(),
        )
            .prop_map(|(client_seq, x, y, tool, selection_hash)| {
                Frame::PresenceLocal(PresenceLocal {
                    client_seq,
                    x,
                    y,
                    tool,
                    selection_hash,
                })
            });

        let control = (
            prop_oneof![
                Just(ControlCode::ReadOnly),
                Just(ControlCode::LimitReached),
                Just(ControlCode::RoleChanged),
                Just(ControlCode::VersionRestored),
                Just(ControlCode::ServerRestarting),
            ],
            "[a-zA-Z0-9 ._-]{0,64}",
        )
            .prop_map(|(code, detail)| Frame::Control(ControlMessage { code, detail }));

        let control_ack = prop::collection::vec(any::<u8>(), 0..32)
            .prop_map(|v| Frame::ControlAck(Bytes::from(v)));

        prop_oneof![
            sync1,
            sync2,
            update,
            presence_local,
            arb_presence_batch(),
            arb_live_stroke(),
            control,
            control_ack,
        ]
    }

    proptest! {
        #[test]
        fn roundtrips_every_valid_frame(frame in arb_frame()) {
            let encoded = frame.encode(DEFAULT_MAX_FRAME_BYTES).expect("encode succeeds");
            let decoded = Frame::decode(&encoded, DEFAULT_MAX_FRAME_BYTES).expect("decode succeeds");
            prop_assert_eq!(decoded, frame);
        }

        #[test]
        fn decoder_never_panics_on_arbitrary_bytes(data in prop::collection::vec(any::<u8>(), 0..4096)) {
            let bytes = Bytes::from(data);
            let _ = Frame::decode(&bytes, DEFAULT_MAX_FRAME_BYTES);
            let _ = decode_yjs_state_vector(&bytes);
            let _ = decode_yjs_update(&bytes);
        }
    }
}
