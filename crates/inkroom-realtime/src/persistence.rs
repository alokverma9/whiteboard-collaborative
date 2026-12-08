//! Persistence port and Yjs V1/V2 storage codec helpers for room actors (`P09-02`..`P09-06`).
//!
//! `inkroom-realtime` never depends on `SQLx` or `object_store`; instead, `inkroom-server`
//! implements [`RoomPersistence`] and injects it into [`crate::room::RoomRegistry`].

use std::future::Future;
use std::pin::Pin;

use bytes::Bytes;
use inkroom_core::{ids::BoardId, plans::PlanLimits};
use thiserror::Error;
use yrs::{
    Doc, Map, Options, ReadTxn, StateVector, Transact, Update, updates::decoder::Decode,
    updates::encoder::Encode,
};

use crate::protocol::CodecError;

/// Boxed future alias for object-safe async persistence operations.
pub type PersistFuture<'a, T> =
    Pin<Box<dyn Future<Output = Result<T, PersistenceError>> + Send + 'a>>;

/// Errors returned by a [`RoomPersistence`] backend.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum PersistenceError {
    /// Target board was not found or was soft-deleted.
    #[error("board not found or deleted")]
    BoardNotFound,

    /// Transient or structural storage backend failure.
    #[error("persistence backend error: {0}")]
    Backend(String),
}

/// One persisted V2 update row from `board_updates`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PersistedUpdate {
    /// Monotonic `board_updates.id`.
    pub id: i64,
    /// V2-encoded Yjs update payload.
    pub data: Bytes,
}

/// Snapshot + update tail + plan limits loaded when activating a room.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoadedRoomState {
    /// Latest compacted V2 snapshot bytes, if any.
    pub snapshot: Option<Bytes>,
    /// Highest `board_updates.id` folded into `snapshot`.
    pub snapshot_update_id: i64,
    /// Uncompacted V2 update tail (`id > snapshot_update_id`, ascending).
    pub tail_updates: Vec<PersistedUpdate>,
    /// Effective plan limits for this board.
    pub plan_limits: PlanLimits,
}

/// Summary metrics derived from applying a [`LoadedRoomState`] to a fresh [`Doc`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LoadedDocSummary {
    /// Highest `board_updates.id` applied (or `snapshot_update_id` if tail is empty).
    pub highest_update_id: i64,
    /// Number of uncompacted tail rows loaded.
    pub tail_rows: usize,
    /// Total encoded bytes across uncompacted tail rows.
    pub tail_bytes: usize,
    /// Object count inside the root `"objects"` map after load.
    pub object_count: usize,
    /// Encoded V2 document size in bytes after load.
    pub doc_bytes: usize,
}

/// Persistence backend abstraction implemented by `inkroom-server`.
pub trait RoomPersistence: Send + Sync + 'static {
    /// Load snapshot, update tail, and plan limits for `board_id`.
    fn load_room(&self, board_id: BoardId) -> PersistFuture<'_, LoadedRoomState>;

    /// Append a merged V2 update batch to `board_updates` and return the new row ID.
    fn append_updates(
        &self,
        board_id: BoardId,
        merged_v2: Bytes,
        object_count: i32,
    ) -> PersistFuture<'_, i64>;

    /// Persist a full V2 snapshot and delete compacted `board_updates` through `through_update_id`.
    fn save_snapshot_and_compact(
        &self,
        board_id: BoardId,
        snapshot_v2: Bytes,
        through_update_id: i64,
        object_count: i32,
        size_bytes: i64,
    ) -> PersistFuture<'_, ()>;
}

/// Merge a non-empty slice of Yjs V1 updates (`merge_updates_v1` semantics) and encode as V2 storage format (`D-015`).
pub fn merge_v1_updates_to_v2(updates: &[Bytes]) -> Result<Bytes, CodecError> {
    if updates.is_empty() {
        return Err(CodecError::InvalidYjsPayload);
    }
    let mut parsed = Vec::with_capacity(updates.len());
    for raw in updates {
        let update = Update::decode_v1(raw).map_err(|_| CodecError::InvalidYjsPayload)?;
        parsed.push(update);
    }
    Ok(Bytes::from(Update::merge_updates(parsed).encode_v2()))
}

/// Encode the entire [`Doc`] state as a Yjs V2 update (`D-015`).
pub fn encode_doc_v2(doc: &Doc) -> Bytes {
    let txn = doc.transact();
    Bytes::from(txn.encode_state_as_update_v2(&StateVector::default()))
}

/// Count objects currently stored in the document's root `"objects"` map.
pub fn count_doc_objects(doc: &Doc) -> usize {
    let txn = doc.transact();
    txn.get_map("objects")
        .map_or(0, |objects| objects.len(&txn) as usize)
}

/// Construct a fresh GC-enabled [`Doc`] and apply a [`LoadedRoomState`] (snapshot + tail).
pub fn build_doc_from_loaded(
    loaded: &LoadedRoomState,
) -> Result<(Doc, LoadedDocSummary), PersistenceError> {
    let doc = Doc::with_options(Options {
        skip_gc: false,
        ..Options::default()
    });

    if let Some(snapshot_bytes) = &loaded.snapshot {
        let update = Update::decode_v2(snapshot_bytes)
            .map_err(|err| PersistenceError::Backend(format!("invalid v2 snapshot: {err}")))?;
        let mut txn = doc.transact_mut();
        txn.apply_update(update).map_err(|err| {
            PersistenceError::Backend(format!("failed to apply v2 snapshot: {err}"))
        })?;
    }

    let mut highest_update_id = loaded.snapshot_update_id;
    let mut tail_bytes = 0_usize;
    for row in &loaded.tail_updates {
        tail_bytes = tail_bytes.saturating_add(row.data.len());
        let update = Update::decode_v2(&row.data).map_err(|err| {
            PersistenceError::Backend(format!("invalid v2 tail update {}: {err}", row.id))
        })?;
        let mut txn = doc.transact_mut();
        txn.apply_update(update).map_err(|err| {
            PersistenceError::Backend(format!("failed to apply v2 tail update {}: {err}", row.id))
        })?;
        highest_update_id = highest_update_id.max(row.id);
    }

    let object_count = count_doc_objects(&doc);
    let doc_bytes = encode_doc_v2(&doc).len();

    Ok((
        doc,
        LoadedDocSummary {
            highest_update_id,
            tail_rows: loaded.tail_updates.len(),
            tail_bytes,
            object_count,
            doc_bytes,
        },
    ))
}
