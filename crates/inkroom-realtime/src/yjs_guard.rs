//! Defensive pre-validation for untrusted Yjs V1 state vectors and updates.
//!
//! `yrs 0.28` contains debug assertions and unchecked bounds in its V1 decoder
//! (such as 53-bit `ClientID` assertions, `u32` clock additions, `i32` length casts
//! in `ItemContent::JSON`, unbounded recursive `Any::decode`, and 64-bit shifts in
//! `read_var_i64`). Validating untrusted V1 payloads here prevents panics, stack
//! exhaustion, and allocation bombs before `yrs` touches the bytes (`S-18`).

use yrs::{StateVector, Update, block::ClientID, updates::decoder::Decode};

use crate::protocol::{CodecError, FrameType};

const MAX_CLIENT_ID: u64 = (1u64 << 53) - 1;
const MAX_ANY_DEPTH: usize = 32;
const MAX_JSON_BLOCK_ITEMS: usize = 4096;
const MAX_ANY_COLLECTION_ITEMS: usize = 16_384;

// yrs V1 block/type constants (verified against `yrs 0.28.2`).
const BLOCK_GC_REF_NUMBER: u8 = 0;
const BLOCK_ITEM_DELETED_REF_NUMBER: u8 = 1;
const BLOCK_ITEM_JSON_REF_NUMBER: u8 = 2;
const BLOCK_ITEM_BINARY_REF_NUMBER: u8 = 3;
const BLOCK_ITEM_STRING_REF_NUMBER: u8 = 4;
const BLOCK_ITEM_EMBED_REF_NUMBER: u8 = 5;
const BLOCK_ITEM_FORMAT_REF_NUMBER: u8 = 6;
const BLOCK_ITEM_TYPE_REF_NUMBER: u8 = 7;
const BLOCK_ITEM_ANY_REF_NUMBER: u8 = 8;
const BLOCK_ITEM_DOC_REF_NUMBER: u8 = 9;
const BLOCK_SKIP_REF_NUMBER: u8 = 10;

const HAS_RIGHT_ORIGIN: u8 = 0b0100_0000;
const HAS_ORIGIN: u8 = 0b1000_0000;
const HAS_PARENT_SUB: u8 = 0b0010_0000;

const TYPE_REFS_ARRAY: u8 = 0;
const TYPE_REFS_MAP: u8 = 1;
const TYPE_REFS_TEXT: u8 = 2;
const TYPE_REFS_XML_ELEMENT: u8 = 3;
const TYPE_REFS_XML_FRAGMENT: u8 = 4;
const TYPE_REFS_XML_HOOK: u8 = 5;
const TYPE_REFS_XML_TEXT: u8 = 6;
const TYPE_REFS_DOC: u8 = 9;
const TYPE_REFS_UNDEFINED: u8 = 15;

/// Validate and decode an untrusted Yjs V1 state vector without risking panics or OOM.
pub fn decode_yjs_state_vector(payload: &[u8]) -> Result<StateVector, CodecError> {
    if payload.is_empty() {
        return Err(CodecError::EmptyPayload(FrameType::SyncStep1.as_u8()));
    }
    let mut r = YjsReader::new(payload);
    let len = r.read_var_u32()? as usize;
    if len > r.remaining() / 2 {
        return Err(CodecError::InvalidYjsPayload);
    }

    let mut entries = Vec::with_capacity(len);
    for _ in 0..len {
        let client = r.read_client_id()?;
        let clock = r.read_var_u32()?;
        entries.push((client, clock));
    }
    if !r.is_eof() {
        return Err(CodecError::InvalidYjsPayload);
    }
    Ok(StateVector::from_iter(entries))
}

/// Validate and decode an untrusted Yjs V1 update without risking panics, OOM, or stack overflow.
pub fn decode_yjs_update(payload: &[u8]) -> Result<Update, CodecError> {
    if payload.is_empty() {
        return Err(CodecError::EmptyPayload(FrameType::Update.as_u8()));
    }
    validate_yjs_update_v1(payload)?;
    Update::decode_v1(payload).map_err(|_| CodecError::InvalidYjsPayload)
}

fn validate_yjs_update_v1(payload: &[u8]) -> Result<(), CodecError> {
    let mut r = YjsReader::new(payload);

    let clients_len = r.read_var_u32()? as usize;
    if clients_len > r.remaining() / 3 {
        return Err(CodecError::InvalidYjsPayload);
    }

    for _ in 0..clients_len {
        let block_count = r.read_var_u32()? as usize;
        let _client = r.read_client_id()?;
        let mut clock = r.read_var_u32()?;
        if block_count > r.remaining() {
            return Err(CodecError::InvalidYjsPayload);
        }

        for _ in 0..block_count {
            let info = r.read_u8()?;
            let block_len = match info {
                BLOCK_SKIP_REF_NUMBER | BLOCK_GC_REF_NUMBER => {
                    let len = r.read_var_u32()?;
                    if len == 0 {
                        return Err(CodecError::InvalidYjsPayload);
                    }
                    len
                }
                _ => {
                    let cant_copy_parent_info = info & (HAS_ORIGIN | HAS_RIGHT_ORIGIN) == 0;
                    if info & HAS_ORIGIN != 0 {
                        let _ = r.read_id()?;
                    }
                    if info & HAS_RIGHT_ORIGIN != 0 {
                        let _ = r.read_id()?;
                    }
                    if cant_copy_parent_info {
                        let parent_info = r.read_var_u32()?;
                        if parent_info == 1 {
                            let _ = r.read_string()?;
                        } else {
                            let _ = r.read_id()?;
                        }
                    }
                    if cant_copy_parent_info && (info & HAS_PARENT_SUB != 0) {
                        let _ = r.read_string()?;
                    }
                    validate_item_content(&mut r, info)?
                }
            };
            clock = clock
                .checked_add(block_len)
                .ok_or(CodecError::InvalidYjsPayload)?;
        }
    }

    // Validate DeleteSet / IdSet.
    let ds_clients_len = r.read_var_u32()? as usize;
    if ds_clients_len > r.remaining() / 3 {
        return Err(CodecError::InvalidYjsPayload);
    }
    for _ in 0..ds_clients_len {
        let _client = r.read_client_id()?;
        let range_len = r.read_var_u32()? as usize;
        if range_len > r.remaining() / 2 {
            return Err(CodecError::InvalidYjsPayload);
        }
        for _ in 0..range_len {
            let start = r.read_var_u32()?;
            let len = r.read_var_u32()?;
            let _end = start
                .checked_add(len)
                .ok_or(CodecError::InvalidYjsPayload)?;
        }
    }

    if !r.is_eof() {
        return Err(CodecError::InvalidYjsPayload);
    }
    Ok(())
}

fn validate_item_content(r: &mut YjsReader<'_>, info: u8) -> Result<u32, CodecError> {
    match info & 0b1111 {
        BLOCK_ITEM_DELETED_REF_NUMBER => r.read_var_u32(),
        BLOCK_ITEM_JSON_REF_NUMBER => {
            let raw_len = r.read_var_u32()?;
            let len = usize::try_from(raw_len).map_err(|_| CodecError::InvalidYjsPayload)?;
            if len > MAX_JSON_BLOCK_ITEMS || len > r.remaining() {
                return Err(CodecError::InvalidYjsPayload);
            }
            let mut total_utf16_or_len: u32 = 0;
            for _ in 0..=len {
                let s = r.read_string()?;
                let s_len = u32::try_from(s.len()).map_err(|_| CodecError::InvalidYjsPayload)?;
                total_utf16_or_len = total_utf16_or_len
                    .checked_add(s_len)
                    .ok_or(CodecError::InvalidYjsPayload)?;
            }
            Ok(total_utf16_or_len.max(1))
        }
        BLOCK_ITEM_BINARY_REF_NUMBER => {
            let _ = r.read_buf()?;
            Ok(1)
        }
        BLOCK_ITEM_STRING_REF_NUMBER => {
            let s = r.read_string()?;
            u32::try_from(s.encode_utf16().count()).map_err(|_| CodecError::InvalidYjsPayload)
        }
        BLOCK_ITEM_EMBED_REF_NUMBER => {
            let src = r.read_string()?;
            let _: serde_json::Value =
                serde_json::from_str(src).map_err(|_| CodecError::InvalidYjsPayload)?;
            Ok(1)
        }
        BLOCK_ITEM_FORMAT_REF_NUMBER => {
            let _key = r.read_string()?;
            let src = r.read_string()?;
            let _: serde_json::Value =
                serde_json::from_str(src).map_err(|_| CodecError::InvalidYjsPayload)?;
            Ok(1)
        }
        BLOCK_ITEM_TYPE_REF_NUMBER => {
            let type_ref = r.read_u8()?;
            match type_ref {
                TYPE_REFS_ARRAY
                | TYPE_REFS_MAP
                | TYPE_REFS_TEXT
                | TYPE_REFS_XML_FRAGMENT
                | TYPE_REFS_XML_HOOK
                | TYPE_REFS_XML_TEXT
                | TYPE_REFS_DOC
                | TYPE_REFS_UNDEFINED => {}
                TYPE_REFS_XML_ELEMENT => {
                    let _ = r.read_string()?;
                }
                _ => return Err(CodecError::InvalidYjsPayload),
            }
            Ok(1)
        }
        BLOCK_ITEM_ANY_REF_NUMBER => {
            let len = r.read_var_u32()? as usize;
            if len > MAX_ANY_COLLECTION_ITEMS || len > r.remaining() {
                return Err(CodecError::InvalidYjsPayload);
            }
            for _ in 0..len {
                validate_any(r, 0)?;
            }
            u32::try_from(len).map_err(|_| CodecError::InvalidYjsPayload)
        }
        BLOCK_ITEM_DOC_REF_NUMBER => {
            let _guid = r.read_string()?;
            validate_any(r, 0)?;
            Ok(1)
        }
        _ => Err(CodecError::InvalidYjsPayload),
    }
}

fn validate_any(r: &mut YjsReader<'_>, depth: usize) -> Result<(), CodecError> {
    if depth >= MAX_ANY_DEPTH {
        return Err(CodecError::InvalidYjsPayload);
    }
    match r.read_u8()? {
        127 | 126 | 121 | 120 => Ok(()),
        125 => {
            let _ = r.read_var_i64()?;
            Ok(())
        }
        124 => {
            let _ = r.read_exact(4)?;
            Ok(())
        }
        123 | 122 => {
            let _ = r.read_exact(8)?;
            Ok(())
        }
        119 => {
            let _ = r.read_string()?;
            Ok(())
        }
        118 => {
            let len = r.read_var_u64()?;
            let len = usize::try_from(len).map_err(|_| CodecError::InvalidYjsPayload)?;
            if len > MAX_ANY_COLLECTION_ITEMS || len > r.remaining() / 2 {
                return Err(CodecError::InvalidYjsPayload);
            }
            for _ in 0..len {
                let _ = r.read_string()?;
                validate_any(r, depth + 1)?;
            }
            Ok(())
        }
        117 => {
            let len = r.read_var_u64()?;
            let len = usize::try_from(len).map_err(|_| CodecError::InvalidYjsPayload)?;
            if len > MAX_ANY_COLLECTION_ITEMS || len > r.remaining() {
                return Err(CodecError::InvalidYjsPayload);
            }
            for _ in 0..len {
                validate_any(r, depth + 1)?;
            }
            Ok(())
        }
        116 => {
            let _ = r.read_buf()?;
            Ok(())
        }
        _ => Err(CodecError::InvalidYjsPayload),
    }
}

struct YjsReader<'a> {
    buf: &'a [u8],
}

impl<'a> YjsReader<'a> {
    const fn new(buf: &'a [u8]) -> Self {
        Self { buf }
    }

    const fn remaining(&self) -> usize {
        self.buf.len()
    }

    const fn is_eof(&self) -> bool {
        self.buf.is_empty()
    }

    fn read_u8(&mut self) -> Result<u8, CodecError> {
        let (&first, rest) = self
            .buf
            .split_first()
            .ok_or(CodecError::InvalidYjsPayload)?;
        self.buf = rest;
        Ok(first)
    }

    fn read_exact(&mut self, len: usize) -> Result<&'a [u8], CodecError> {
        let (head, tail) = self
            .buf
            .split_at_checked(len)
            .ok_or(CodecError::InvalidYjsPayload)?;
        self.buf = tail;
        Ok(head)
    }

    fn read_var_u64(&mut self) -> Result<u64, CodecError> {
        let mut num: u64 = 0;
        let mut shift: u32 = 0;
        for step in 0..10 {
            let b = self.read_u8()?;
            let low = u64::from(b & 0x7F);
            if step == 9 && (b & 0x80 != 0 || low > 1) {
                return Err(CodecError::InvalidYjsPayload);
            }
            num |= low << shift;
            if b & 0x80 == 0 {
                return Ok(num);
            }
            shift += 7;
        }
        Err(CodecError::InvalidYjsPayload)
    }

    fn read_var_u32(&mut self) -> Result<u32, CodecError> {
        let val = self.read_var_u64()?;
        u32::try_from(val).map_err(|_| CodecError::InvalidYjsPayload)
    }

    fn read_var_i64(&mut self) -> Result<i64, CodecError> {
        let first = self.read_u8()?;
        let mut num = i64::from(first & 0x3F);
        let is_negative = first & 0x40 != 0;
        if first & 0x80 == 0 {
            return Ok(if is_negative { -num } else { num });
        }
        let mut shift: u32 = 6;
        for _ in 0..9 {
            let b = self.read_u8()?;
            let low = i64::from(b & 0x7F);
            if shift == 62 && (b & 0x80 != 0 || low > 1) {
                return Err(CodecError::InvalidYjsPayload);
            }
            num |= low << shift;
            if b & 0x80 == 0 {
                return Ok(if is_negative { -num } else { num });
            }
            shift += 7;
        }
        Err(CodecError::InvalidYjsPayload)
    }

    fn read_client_id(&mut self) -> Result<ClientID, CodecError> {
        let raw = self.read_var_u64()?;
        if raw > MAX_CLIENT_ID {
            return Err(CodecError::InvalidYjsPayload);
        }
        Ok(ClientID::new(raw))
    }

    fn read_id(&mut self) -> Result<(ClientID, u32), CodecError> {
        let client = self.read_client_id()?;
        let clock = self.read_var_u32()?;
        Ok((client, clock))
    }

    fn read_buf(&mut self) -> Result<&'a [u8], CodecError> {
        let len = self.read_var_u32()? as usize;
        self.read_exact(len)
    }

    fn read_string(&mut self) -> Result<&'a str, CodecError> {
        let buf = self.read_buf()?;
        std::str::from_utf8(buf).map_err(|_| CodecError::InvalidYjsPayload)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use super::*;
    use yrs::{Doc, Map, Options, ReadTxn, Text, Transact, updates::encoder::Encode};

    #[test]
    fn accepts_real_yrs_updates_and_state_vectors() {
        let doc1 = Doc::with_options(Options {
            client_id: ClientID::new(42),
            skip_gc: false,
            ..Options::default()
        });
        let objects = doc1.get_or_insert_map("objects");
        {
            let mut txn = doc1.transact_mut();
            let obj = objects.insert(&mut txn, "obj-1", yrs::MapPrelim::default());
            obj.insert(&mut txn, "type", "rect");
            obj.insert(&mut txn, "x", 120.5_f64);
            let txt = obj.insert(&mut txn, "text", yrs::TextPrelim::new("hello"));
            txt.push(&mut txn, " world");
        }
        let sv_bytes = doc1.transact().state_vector().encode_v1();
        let sv = decode_yjs_state_vector(&sv_bytes).unwrap();
        assert_eq!(sv.get(&ClientID::new(42)), 15);

        let update_bytes = doc1
            .transact()
            .encode_state_as_update_v1(&StateVector::default());
        let update = decode_yjs_update(&update_bytes).unwrap();

        let doc2 = Doc::new();
        doc2.transact_mut().apply_update(update).unwrap();
        let sv2 = doc2.transact().state_vector().encode_v1();
        assert_eq!(decode_yjs_state_vector(&sv2).unwrap(), sv);

        // Delete item and verify GC/delete-set update validates cleanly.
        {
            let mut txn = doc1.transact_mut();
            objects.remove(&mut txn, "obj-1");
        }
        let del_update = doc1.transact().encode_diff_v1(&sv);
        let decoded_del = decode_yjs_update(&del_update).unwrap();
        doc2.transact_mut().apply_update(decoded_del).unwrap();
    }

    #[test]
    fn rejects_53bit_overflow_client_ids_without_panicking() {
        // StateVector with 1 entry, client_id = 1 << 53, clock = 1
        // 1 << 53 in varuint: 7*7=49, 8th byte = 0x10 -> [0x80; 7] + [0x10] -> wait: 53 = 7*7 + 4 -> 0x80*7, 0x10
        let sv = [0x01, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x10, 0x01];
        assert_eq!(
            decode_yjs_state_vector(&sv),
            Err(CodecError::InvalidYjsPayload)
        );
    }
}
