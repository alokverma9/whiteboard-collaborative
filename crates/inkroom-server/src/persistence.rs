//! `inkroom-realtime` [`RoomPersistence`] adapter backed by `PostgreSQL` and [`BlobStore`].

use std::sync::Mutex;

use bytes::Bytes;
use inkroom_core::{
    board::VersionKind,
    ids::{BoardId, UserId, VersionId},
};
use inkroom_realtime::persistence::{
    LoadedRoomState, PersistFuture, PersistedUpdate, PersistenceError, RoomPersistence,
};
use inkroom_store::{
    BlobStore, BoardUpdatesRepo, BoardVersionRepo, CreateBoardVersion, PgPool, StoreError,
};
use time::OffsetDateTime;

/// Persistence adapter connecting [`inkroom_realtime`] room actors to `inkroom-store`.
#[derive(Debug)]
pub struct ServerRoomPersistence {
    pool: PgPool,
    blob_store: BlobStore,
    last_snapshot_ts: Mutex<i128>,
}

impl ServerRoomPersistence {
    /// Construct a new [`ServerRoomPersistence`] over `pool` and `blob_store`.
    pub fn new(pool: PgPool, blob_store: BlobStore) -> Self {
        Self {
            pool,
            blob_store,
            last_snapshot_ts: Mutex::new(0),
        }
    }

    fn next_snapshot_ts(&self) -> i128 {
        let now = OffsetDateTime::now_utc().unix_timestamp_nanos();
        let mut guard = self
            .last_snapshot_ts
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let ts = if now <= *guard { *guard + 1 } else { now };
        *guard = ts;
        ts
    }
}

impl RoomPersistence for ServerRoomPersistence {
    fn load_room(&self, board_id: BoardId) -> PersistFuture<'_, LoadedRoomState> {
        Box::pin(async move {
            let loaded = BoardUpdatesRepo::load_persistence_state(&self.pool, board_id)
                .await
                .map_err(|err| PersistenceError::Backend(err.to_string()))?;

            let Some((state, tail_rows)) = loaded else {
                return Err(PersistenceError::BoardNotFound);
            };

            let snapshot = match state.snapshot_key {
                Some(key) => {
                    let bytes = self
                        .blob_store
                        .get_snapshot(&key)
                        .await
                        .map_err(|err| PersistenceError::Backend(err.to_string()))?;
                    Some(bytes)
                }
                None => None,
            };

            let tail_updates = tail_rows
                .into_iter()
                .map(|r| PersistedUpdate {
                    id: r.id,
                    data: r.data,
                })
                .collect();

            Ok(LoadedRoomState {
                snapshot,
                snapshot_update_id: state.snapshot_update_id,
                tail_updates,
                plan_limits: state.effective_plan.limits(),
            })
        })
    }

    fn append_updates(
        &self,
        board_id: BoardId,
        merged_v2: Bytes,
        object_count: i32,
    ) -> PersistFuture<'_, i64> {
        Box::pin(async move {
            BoardUpdatesRepo::append_update(&self.pool, board_id, &merged_v2, object_count)
                .await
                .map_err(|err| match err {
                    StoreError::NotFound => PersistenceError::BoardNotFound,
                    other => PersistenceError::Backend(other.to_string()),
                })
        })
    }

    fn save_snapshot_and_compact(
        &self,
        board_id: BoardId,
        snapshot_v2: Bytes,
        through_update_id: i64,
        object_count: i32,
        size_bytes: i64,
    ) -> PersistFuture<'_, ()> {
        Box::pin(async move {
            let ts = self.next_snapshot_ts();
            let key = self
                .blob_store
                .put_snapshot(board_id, ts, snapshot_v2)
                .await
                .map_err(|err| PersistenceError::Backend(err.to_string()))?;

            BoardUpdatesRepo::record_compaction(
                &self.pool,
                board_id,
                &key,
                through_update_id,
                object_count,
                size_bytes,
            )
            .await
            .map_err(|err| match err {
                StoreError::NotFound => PersistenceError::BoardNotFound,
                other => PersistenceError::Backend(other.to_string()),
            })
        })
    }

    fn save_version_checkpoint(
        &self,
        board_id: BoardId,
        kind: VersionKind,
        label: Option<String>,
        created_by: Option<UserId>,
        snapshot_v2: Bytes,
        object_count: i32,
    ) -> PersistFuture<'_, VersionId> {
        Box::pin(async move {
            let version_id = VersionId::new_v7();
            let size_bytes = i64::try_from(snapshot_v2.len()).unwrap_or(i64::MAX);
            let blob_key = self
                .blob_store
                .put_version(board_id, version_id, snapshot_v2)
                .await
                .map_err(|err| PersistenceError::Backend(err.to_string()))?;

            BoardVersionRepo::insert(
                &self.pool,
                &CreateBoardVersion {
                    id: version_id,
                    board_id,
                    kind,
                    label,
                    blob_key,
                    size_bytes,
                    object_count,
                    created_by,
                },
            )
            .await
            .map_err(|err| match err {
                StoreError::NotFound => PersistenceError::BoardNotFound,
                other => PersistenceError::Backend(other.to_string()),
            })?;

            Ok(version_id)
        })
    }
}
