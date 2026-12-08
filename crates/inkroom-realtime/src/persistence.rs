//! Persistence port and Yjs V1/V2 storage codec helpers for room actors (`P09-02`..`P09-06`).
//!
//! `inkroom-realtime` never depends on `SQLx` or `object_store`; instead, `inkroom-server`
//! implements [`RoomPersistence`] and injects it into [`crate::room::RoomRegistry`].

use std::future::Future;
use std::pin::Pin;

use bytes::Bytes;
use inkroom_core::{
    board::VersionKind,
    ids::{BoardId, UserId, VersionId},
    plans::PlanLimits,
};
use thiserror::Error;
use yrs::{
    Array, ArrayPrelim, Doc, GetString, Map, MapPrelim, MapRef, Options, Out, ReadTxn, StateVector,
    TextPrelim, Transact, Update, WriteTxn, updates::decoder::Decode, updates::encoder::Encode,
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

    /// Persist a version checkpoint (`auto`, `manual`, `pre_restore`).
    fn save_version_checkpoint(
        &self,
        _board_id: BoardId,
        _kind: VersionKind,
        _label: Option<String>,
        _created_by: Option<UserId>,
        _snapshot_v2: Bytes,
        _object_count: i32,
    ) -> PersistFuture<'_, VersionId> {
        Box::pin(async {
            Err(PersistenceError::Backend(
                "version checkpoints not supported".to_owned(),
            ))
        })
    }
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

/// Transcode a stored V2 version snapshot into a Yjs V1 update for client read-only preview.
pub fn v2_snapshot_to_v1(v2_bytes: &[u8]) -> Result<Bytes, PersistenceError> {
    let update = Update::decode_v2(v2_bytes)
        .map_err(|err| PersistenceError::Backend(format!("invalid v2 version snapshot: {err}")))?;
    Ok(Bytes::from(update.encode_v1()))
}

/// Output of applying a version restore as a single forward edit transaction (`D-017`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RestoreEditResult {
    /// V2 snapshot of the document state immediately *before* the restore.
    pub pre_restore_v2: Bytes,
    /// Object count immediately *before* the restore.
    pub pre_object_count: usize,
    /// Yjs V1 forward-edit update produced by the single restore transaction.
    pub forward_update_v1: Bytes,
    /// Object count after the restore.
    pub new_object_count: usize,
    /// Encoded V2 document size after the restore.
    pub new_doc_bytes: usize,
}

/// Load `target_v2` into a scratch doc and apply it to `doc` in a single forward-edit transaction:
/// delete objects absent from the checkpoint and overwrite the rest (`ARCHITECTURE.md` §5, `D-017`).
pub fn apply_restore_forward_edit(
    doc: &Doc,
    target_v2: &[u8],
) -> Result<RestoreEditResult, PersistenceError> {
    let pre_restore_v2 = encode_doc_v2(doc);
    let pre_object_count = count_doc_objects(doc);

    let scratch = Doc::with_options(Options {
        skip_gc: false,
        ..Options::default()
    });
    let update = Update::decode_v2(target_v2)
        .map_err(|err| PersistenceError::Backend(format!("invalid v2 version snapshot: {err}")))?;
    {
        let mut scratch_txn = scratch.transact_mut();
        scratch_txn.apply_update(update).map_err(|err| {
            PersistenceError::Backend(format!("failed to apply v2 version snapshot: {err}"))
        })?;
    }

    let before_sv = doc.transact().state_vector();

    {
        let scratch_txn = scratch.transact();
        let scratch_objects = scratch_txn.get_map("objects");
        let mut live_txn = doc.transact_mut();
        let live_objects = live_txn.get_or_insert_map("objects");

        let mut keys_to_delete: Vec<String> = Vec::new();
        for (key, _) in live_objects.iter(&live_txn) {
            let keep = scratch_objects
                .as_ref()
                .is_some_and(|m| m.contains_key(&scratch_txn, key));
            if !keep {
                keys_to_delete.push(key.to_owned());
            }
        }
        for key in keys_to_delete {
            live_objects.remove(&mut live_txn, &key);
        }

        if let Some(src_objects) = scratch_objects {
            for (key, val) in src_objects.iter(&scratch_txn) {
                copy_out_to_map(&scratch_txn, &mut live_txn, &live_objects, key, val);
            }
        }
    }

    let forward_update_v1 = {
        let txn = doc.transact();
        Bytes::from(txn.encode_state_as_update_v1(&before_sv))
    };
    let new_object_count = count_doc_objects(doc);
    let new_doc_bytes = encode_doc_v2(doc).len();

    Ok(RestoreEditResult {
        pre_restore_v2,
        pre_object_count,
        forward_update_v1,
        new_object_count,
        new_doc_bytes,
    })
}

fn copy_out_to_map(
    src_txn: &yrs::Transaction<'_>,
    dst_txn: &mut yrs::TransactionMut<'_>,
    dst_map: &MapRef,
    key: &str,
    val: Out,
) {
    match val {
        Out::Any(any) => {
            dst_map.insert(dst_txn, key, any);
        }
        Out::YText(src_text) => {
            let text_str = src_text.get_string(src_txn);
            dst_map.insert(dst_txn, key, TextPrelim::new(text_str));
        }
        Out::YMap(src_child) => {
            let dst_child = dst_map.insert(dst_txn, key, MapPrelim::default());
            for (child_k, child_v) in src_child.iter(src_txn) {
                copy_out_to_map(src_txn, dst_txn, &dst_child, child_k, child_v);
            }
        }
        Out::YArray(src_arr) => {
            let items: Vec<yrs::Any> = src_arr
                .iter(src_txn)
                .filter_map(|item| match item {
                    Out::Any(a) => Some(a),
                    _ => None,
                })
                .collect();
            dst_map.insert(dst_txn, key, ArrayPrelim::from(items));
        }
        _ => {}
    }
}
