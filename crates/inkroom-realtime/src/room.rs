//! Room registry and room-per-actor CRDT/presence coordinator (`D-003`, `P06-05`, `P06-06`).
//!
//! Each active board is owned by a single Tokio task (`RoomActor`) that owns the
//! `yrs::Doc` (with GC enabled), active peer table, and coalesced presence state.
//! No locks are held on the hot path and no `yrs` transaction is ever held across `.await`.

use std::collections::HashMap;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicU32, AtomicU64, Ordering},
};
use std::time::{Duration, Instant};

use bytes::{Bytes, BytesMut};
use inkroom_core::{
    board::{Action, Role, VersionKind, can},
    ids::{BoardId, UserId},
    plans::PlanLimits,
};
use thiserror::Error;
use tokio::sync::{Notify, Semaphore, mpsc, oneshot};
use yrs::{Doc, Options, ReadTxn, Transact, updates::encoder::Encode};

use crate::{
    metrics,
    persistence::{
        LoadedRoomState, PersistenceError, RestoreEditResult, RoomPersistence,
        apply_restore_forward_edit, build_doc_from_loaded, count_doc_objects, encode_doc_v2,
        merge_v1_updates_to_v2,
    },
    presence::RoomPresence,
    protocol::{
        ControlCode, ControlMessage, DEFAULT_MAX_FRAME_BYTES, Frame, FrameType, PresenceBatch,
        PresenceLocal, decode_yjs_state_vector, decode_yjs_update, encode_raw_yjs_frame,
    },
    queues::{CloseReason, DisconnectSignal, LossyQueue},
};

/// Configuration bounds and intervals for [`RoomRegistry`] and [`RoomActor`].
#[derive(Debug, Clone)]
pub struct RoomConfig {
    /// Idle timeout before an empty room actor evicts itself (default 300 s).
    pub idle_timeout: Duration,
    /// Maximum concurrent connections per board room (default 50).
    pub max_connections_per_room: usize,
    /// Maximum concurrent active rooms on this node (default 10,000, `S-16`).
    pub max_active_rooms: usize,
    /// Maximum incoming/outgoing binary WebSocket frame bytes (default 1 MiB).
    pub max_frame_bytes: usize,
    /// Bounded reliable outbound queue capacity per connection (default 256).
    pub reliable_queue_cap: usize,
    /// Bounded drop-oldest lossy outbound queue capacity per connection (default 64).
    pub lossy_queue_cap: usize,
    /// Coalesced presence broadcast interval (default 20 ms = 50 Hz).
    pub presence_tick: Duration,
    /// Server WebSocket ping interval (default 20 s).
    pub heartbeat_interval: Duration,
    /// Maximum time without client pong before closing connection (default 60 s).
    pub heartbeat_timeout: Duration,
    /// Sustained `UPDATE` frames/s per connection (default 200).
    pub update_rate_per_sec: u32,
    /// Burst `UPDATE` frames per connection (default 400).
    pub update_burst: u32,
    /// Maximum malformed frame/update strikes before closing connection (default 5).
    pub max_strikes: u32,
    /// Bounded inbound command channel capacity per room actor.
    pub room_command_queue_cap: usize,
    /// Write-behind persistence flush interval (default 1 s).
    pub flush_interval: Duration,
    /// Write-behind byte threshold triggering an immediate flush (default 64 KiB).
    pub flush_threshold_bytes: usize,
    /// Maximum buffered unpersisted update bytes per room before pausing writes (default 8 MiB).
    pub max_pending_persist_bytes: usize,
    /// Base backoff duration when persistence flush fails (default 250 ms).
    pub persist_retry_base: Duration,
    /// Maximum backoff duration when persistence flush fails (default 30 s).
    pub persist_retry_max: Duration,
    /// Uncompacted `board_updates` row threshold triggering snapshot compaction (default 500).
    pub compaction_tail_rows: usize,
    /// Uncompacted `board_updates` byte threshold triggering snapshot compaction (default 2 MiB).
    pub compaction_tail_bytes: usize,
    /// Maximum time allowed for flushing all active rooms during shutdown (default 15 s).
    pub shutdown_flush_timeout: Duration,
    /// Interval of active editing before taking an automatic version checkpoint (default 10 min).
    pub checkpoint_interval: Duration,
    /// Optional fallback plan limits when running without a persistence backend (for tests).
    pub default_plan_limits: Option<inkroom_core::plans::PlanLimits>,
}

impl Default for RoomConfig {
    fn default() -> Self {
        Self {
            idle_timeout: Duration::from_secs(300),
            max_connections_per_room: 50,
            max_active_rooms: 10_000,
            max_frame_bytes: DEFAULT_MAX_FRAME_BYTES,
            reliable_queue_cap: 256,
            lossy_queue_cap: 64,
            presence_tick: Duration::from_millis(20),
            heartbeat_interval: Duration::from_secs(20),
            heartbeat_timeout: Duration::from_secs(60),
            update_rate_per_sec: 200,
            update_burst: 400,
            max_strikes: 5,
            room_command_queue_cap: 1024,
            flush_interval: Duration::from_secs(1),
            flush_threshold_bytes: 64 * 1024,
            max_pending_persist_bytes: 8 * 1024 * 1024,
            persist_retry_base: Duration::from_millis(250),
            persist_retry_max: Duration::from_secs(30),
            compaction_tail_rows: 500,
            compaction_tail_bytes: 2 * 1024 * 1024,
            shutdown_flush_timeout: Duration::from_secs(15),
            checkpoint_interval: Duration::from_secs(600),
            default_plan_limits: None,
        }
    }
}

/// Atomic strike counter shared between connection reader and room actor (`S-15`).
#[derive(Debug)]
pub struct StrikeCounter {
    strikes: AtomicU32,
    max_strikes: u32,
}

impl StrikeCounter {
    /// Create a new strike counter closing on `max_strikes`.
    pub fn new(max_strikes: u32) -> Arc<Self> {
        Arc::new(Self {
            strikes: AtomicU32::new(0),
            max_strikes: max_strikes.max(1),
        })
    }

    /// Increment the strike count and return `true` if the threshold was reached.
    pub fn record_strike(&self) -> bool {
        let count = self
            .strikes
            .fetch_add(1, Ordering::Relaxed)
            .saturating_add(1);
        count >= self.max_strikes
    }
}

/// Authenticated participant identity supplied by the WebSocket gateway on join.
#[derive(Debug, Clone)]
pub struct PeerIdentity {
    /// Authenticated Inkroom user ID.
    pub user_id: UserId,
    /// User display name.
    pub display_name: String,
    /// Authorized board role.
    pub role: Role,
}

/// Errors returned when attempting to join a board room.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum JoinError {
    /// Room already reached `max_connections_per_room` (`4429`).
    #[error("room has reached maximum concurrent connections")]
    RoomFull,
    /// Room actor exited before processing the join.
    #[error("room closed")]
    RoomClosed,
    /// Server reached `max_active_rooms` (`S-16`).
    #[error("server room capacity reached")]
    RegistryAtCapacity,
    /// Board does not exist or was soft-deleted (`4404`).
    #[error("board not found or deleted")]
    BoardNotFound,
    /// Persisted board state could not be loaded (`1013`).
    #[error("failed to load persisted board state")]
    LoadFailed,
}

/// Live connection subscription returned on a successful room join.
#[derive(Debug)]
pub struct PeerSubscription {
    /// Room-assigned ephemeral connection ID.
    pub conn_id: u32,
    /// Board ID.
    pub board_id: BoardId,
    /// Participant's board role.
    pub role: Role,
    /// Reliable outbound receiver (doc sync/updates + control).
    pub reliable_rx: mpsc::Receiver<Bytes>,
    /// Drop-oldest lossy outbound queue (presence + live strokes).
    pub lossy_queue: Arc<LossyQueue>,
    /// Shared disconnect signal.
    pub disconnect: Arc<DisconnectSignal>,
    /// Shared strike counter.
    pub strikes: Arc<StrikeCounter>,
    /// Handle back to the room actor.
    pub room: RoomHandle,
}

/// Commands processed sequentially by a [`RoomActor`].
#[derive(Debug)]
pub enum RoomCommand {
    /// Register a newly upgraded WebSocket peer.
    Join {
        /// Peer identity and role.
        identity: PeerIdentity,
        /// Reply channel delivering the peer's queues and handle.
        reply: oneshot::Sender<Result<PeerSubscription, JoinError>>,
    },
    /// Remove a disconnected peer.
    Leave {
        /// Connection ID assigned at join.
        conn_id: u32,
    },
    /// Process a decoded inbound binary frame from a connected peer.
    InboundFrame {
        /// Sender connection ID.
        conn_id: u32,
        /// Decoded frame.
        frame: Frame,
        /// Original raw WebSocket frame bytes for zero-copy fan-out.
        raw: Bytes,
    },
    /// Apply a live membership update for `user_id` (`Some(role)` updates role & emits
    /// `CONTROL role_changed`; `None` revokes access and closes with `4403`).
    MemberChanged {
        /// Target user ID.
        user_id: UserId,
        /// New board role, or `None` if membership was revoked.
        role: Option<Role>,
    },
    /// Disconnect all connections belonging to `user_id` (e.g. role revoked `4403`).
    DisconnectUser {
        /// Target user ID.
        user_id: UserId,
        /// WebSocket close reason.
        reason: CloseReason,
    },
    /// Close the entire room immediately (e.g. board deleted `4404`).
    CloseRoom {
        /// WebSocket close reason.
        reason: CloseReason,
    },
    /// Capture the current live document state as `(v2_bytes, object_count)` for a manual version.
    CaptureSnapshot {
        /// Reply channel returning the V2 snapshot and current object count.
        reply: oneshot::Sender<(Bytes, i32)>,
    },
    /// Apply a version restore as a single forward edit transaction (`D-017`) and broadcast
    /// `UPDATE` + `CONTROL version_restored` to all connected peers.
    RestoreVersion {
        /// Target checkpoint V2 bytes.
        target_v2: Bytes,
        /// Human-readable detail for the `CONTROL version_restored` broadcast.
        detail: String,
        /// Reply channel returning the `pre_restore` snapshot and forward update.
        reply: oneshot::Sender<Result<RestoreEditResult, PersistenceError>>,
    },
    /// Graceful server shutdown (`CONTROL server_restarting` + `1012`).
    Shutdown,
}

/// Cheaply cloneable handle to a running room actor.
#[derive(Debug, Clone)]
pub struct RoomHandle {
    board_id: BoardId,
    cmd_tx: mpsc::Sender<RoomCommand>,
}

impl RoomHandle {
    /// Board identifier owned by this room.
    pub const fn board_id(&self) -> BoardId {
        self.board_id
    }

    /// Whether the underlying room actor has stopped receiving commands.
    pub fn is_closed(&self) -> bool {
        self.cmd_tx.is_closed()
    }

    /// Send a command to the room actor.
    pub async fn send(
        &self,
        cmd: RoomCommand,
    ) -> Result<(), Box<mpsc::error::SendError<RoomCommand>>> {
        self.cmd_tx.send(cmd).await.map_err(Box::new)
    }

    /// Attempt to send a command without awaiting, returning `true` if queued.
    pub fn try_send(&self, cmd: RoomCommand) -> bool {
        self.cmd_tx.try_send(cmd).is_ok()
    }
}

#[derive(Debug)]
struct RegisteredRoom {
    instance_id: u64,
    handle: RoomHandle,
}

/// Thread-safe registry mapping active [`BoardId`]s to [`RoomActor`] tasks.
#[derive(Clone)]
pub struct RoomRegistry {
    config: RoomConfig,
    rooms: Arc<Mutex<HashMap<BoardId, RegisteredRoom>>>,
    next_instance_id: Arc<AtomicU64>,
    persistence: Option<Arc<dyn RoomPersistence>>,
    snapshot_semaphore: Arc<Semaphore>,
    shutdown_notify: Arc<Notify>,
}

impl RoomRegistry {
    /// Create a new in-memory [`RoomRegistry`] with the supplied [`RoomConfig`].
    pub fn new(config: RoomConfig) -> Arc<Self> {
        let concurrency = default_snapshot_concurrency();
        Arc::new(Self {
            config,
            rooms: Arc::new(Mutex::new(HashMap::new())),
            next_instance_id: Arc::new(AtomicU64::new(1)),
            persistence: None,
            snapshot_semaphore: Arc::new(Semaphore::new(concurrency)),
            shutdown_notify: Arc::new(Notify::new()),
        })
    }

    /// Create a [`RoomRegistry`] backed by a [`RoomPersistence`] adapter.
    pub fn with_persistence(
        config: RoomConfig,
        persistence: Arc<dyn RoomPersistence>,
    ) -> Arc<Self> {
        let concurrency = default_snapshot_concurrency();
        Arc::new(Self {
            config,
            rooms: Arc::new(Mutex::new(HashMap::new())),
            next_instance_id: Arc::new(AtomicU64::new(1)),
            persistence: Some(persistence),
            snapshot_semaphore: Arc::new(Semaphore::new(concurrency)),
            shutdown_notify: Arc::new(Notify::new()),
        })
    }

    /// Return the configured [`RoomConfig`].
    pub const fn config(&self) -> &RoomConfig {
        &self.config
    }

    /// Return the count of currently registered active rooms.
    pub fn active_rooms_count(&self) -> usize {
        self.rooms
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .len()
    }

    /// Look up an active room for `board_id` or spawn a new [`RoomActor`].
    pub fn get_or_spawn(self: &Arc<Self>, board_id: BoardId) -> Result<RoomHandle, JoinError> {
        let mut guard = self
            .rooms
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);

        if let Some(existing) = guard.get(&board_id)
            && !existing.handle.is_closed()
        {
            return Ok(existing.handle.clone());
        }

        // Remove stale closed entry if present before counting capacity.
        let _ = guard.remove(&board_id);
        if guard.len() >= self.config.max_active_rooms {
            return Err(JoinError::RegistryAtCapacity);
        }

        let instance_id = self.next_instance_id.fetch_add(1, Ordering::Relaxed);
        let (cmd_tx, cmd_rx) = mpsc::channel(self.config.room_command_queue_cap);
        let handle = RoomHandle { board_id, cmd_tx };
        guard.insert(
            board_id,
            RegisteredRoom {
                instance_id,
                handle: handle.clone(),
            },
        );
        metrics::set_rooms_active(guard.len());
        drop(guard);

        let actor = RoomActor::new(
            board_id,
            instance_id,
            handle.clone(),
            cmd_rx,
            self.config.clone(),
            Arc::clone(self),
            self.persistence.clone(),
            Arc::clone(&self.snapshot_semaphore),
        );
        tokio::spawn(actor.run());

        Ok(handle)
    }

    /// Join `board_id`, retrying transparently if the room evicted concurrently.
    pub async fn join(
        self: &Arc<Self>,
        board_id: BoardId,
        identity: PeerIdentity,
    ) -> Result<PeerSubscription, JoinError> {
        for _ in 0..3 {
            let handle = self.get_or_spawn(board_id)?;
            let (reply_tx, reply_rx) = oneshot::channel();
            if handle
                .send(RoomCommand::Join {
                    identity: identity.clone(),
                    reply: reply_tx,
                })
                .await
                .is_err()
            {
                continue;
            }
            match reply_rx.await {
                Ok(Ok(sub)) => return Ok(sub),
                Ok(Err(JoinError::RoomClosed)) | Err(_) => {}
                Ok(Err(err)) => return Err(err),
            }
        }
        Err(JoinError::RoomClosed)
    }

    /// Propagate a membership change (`Some(role)` or revocation `None`) to an active room.
    pub async fn member_changed(&self, board_id: BoardId, user_id: UserId, role: Option<Role>) {
        let handle = {
            let guard = self
                .rooms
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            guard.get(&board_id).map(|entry| entry.handle.clone())
        };
        if let Some(handle) = handle {
            let _ = handle
                .send(RoomCommand::MemberChanged { user_id, role })
                .await;
        }
    }

    /// Disconnect all active sockets for `user_id` in `board_id` if the room is active.
    pub async fn disconnect_user(&self, board_id: BoardId, user_id: UserId, reason: CloseReason) {
        let handle = {
            let guard = self
                .rooms
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            guard.get(&board_id).map(|entry| entry.handle.clone())
        };
        if let Some(handle) = handle {
            let _ = handle
                .send(RoomCommand::DisconnectUser { user_id, reason })
                .await;
        }
    }

    /// Close an active room immediately (for example after board soft-delete `4404`).
    pub async fn close_room(&self, board_id: BoardId, reason: CloseReason) {
        let handle = {
            let guard = self
                .rooms
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            guard.get(&board_id).map(|entry| entry.handle.clone())
        };
        if let Some(handle) = handle {
            let _ = handle.send(RoomCommand::CloseRoom { reason }).await;
        }
    }

    /// Capture a live V2 snapshot from an active room, returning `None` if no room is loaded.
    pub async fn capture_snapshot(&self, board_id: BoardId) -> Option<(Bytes, i32)> {
        let handle = {
            let guard = self
                .rooms
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            guard.get(&board_id).map(|entry| entry.handle.clone())
        };
        let handle = handle?;
        let (tx, rx) = oneshot::channel();
        handle
            .send(RoomCommand::CaptureSnapshot { reply: tx })
            .await
            .ok()?;
        rx.await.ok()
    }

    /// Apply a version restore forward edit on an active room, returning `None` if no room is loaded.
    pub async fn restore_version(
        &self,
        board_id: BoardId,
        target_v2: Bytes,
        detail: String,
    ) -> Option<Result<RestoreEditResult, PersistenceError>> {
        let handle = {
            let guard = self
                .rooms
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            guard.get(&board_id).map(|entry| entry.handle.clone())
        };
        let handle = handle?;
        let (tx, rx) = oneshot::channel();
        handle
            .send(RoomCommand::RestoreVersion {
                target_v2,
                detail,
                reply: tx,
            })
            .await
            .ok()?;
        rx.await.ok()
    }

    /// Gracefully shut down all active rooms (`CONTROL server_restarting` + `1012`)
    /// and wait for room persistence flushes up to `config.shutdown_flush_timeout`.
    pub async fn shutdown_all(&self) {
        let handles: Vec<RoomHandle> = {
            let guard = self
                .rooms
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            guard.values().map(|e| e.handle.clone()).collect()
        };
        for handle in handles {
            let _ = handle.send(RoomCommand::Shutdown).await;
        }

        let deadline = tokio::time::Instant::now() + self.config.shutdown_flush_timeout;
        while self.active_rooms_count() > 0 {
            let notified = self.shutdown_notify.notified();
            if self.active_rooms_count() == 0 {
                break;
            }
            if tokio::time::timeout_at(deadline, notified).await.is_err() {
                tracing::warn!(
                    remaining_rooms = self.active_rooms_count(),
                    timeout_secs = self.config.shutdown_flush_timeout.as_secs(),
                    "timed out waiting for active rooms to finish shutdown flush"
                );
                break;
            }
        }
    }

    fn try_evict(
        &self,
        board_id: BoardId,
        instance_id: u64,
        cmd_rx: &mut mpsc::Receiver<RoomCommand>,
    ) -> bool {
        let mut guard = self
            .rooms
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let matches = guard
            .get(&board_id)
            .is_some_and(|entry| entry.instance_id == instance_id);
        if !matches {
            return true;
        }
        if !cmd_rx.is_empty() {
            return false;
        }
        let _ = guard.remove(&board_id);
        cmd_rx.close();
        metrics::set_rooms_active(guard.len());
        drop(guard);
        self.shutdown_notify.notify_waiters();
        true
    }

    fn remove_on_exit(&self, board_id: BoardId, instance_id: u64) {
        let mut guard = self
            .rooms
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if guard
            .get(&board_id)
            .is_some_and(|entry| entry.instance_id == instance_id)
        {
            let _ = guard.remove(&board_id);
        }
        metrics::set_rooms_active(guard.len());
        drop(guard);
        self.shutdown_notify.notify_waiters();
    }
}

struct PeerEntry {
    user_id: UserId,
    role: Role,
    reliable_tx: mpsc::Sender<Bytes>,
    lossy: Arc<LossyQueue>,
    disconnect: Arc<DisconnectSignal>,
    strikes: Arc<StrikeCounter>,
}

enum PersistJobOutcome {
    Flush {
        batch: Vec<Bytes>,
        batch_bytes: usize,
        elapsed: Duration,
        result: Result<(i64, usize), PersistenceError>,
    },
    Compaction {
        pending_included: Vec<Bytes>,
        pending_included_bytes: usize,
        rows_compacted: usize,
        bytes_compacted: usize,
        snapshot_bytes: usize,
        result: Result<(), PersistenceError>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RoomLifecycle {
    Active,
    EvictingWhenClean,
    ShuttingDown,
}

struct RoomActor {
    board_id: BoardId,
    instance_id: u64,
    handle: RoomHandle,
    cmd_rx: mpsc::Receiver<RoomCommand>,
    config: RoomConfig,
    registry: Arc<RoomRegistry>,
    persistence: Option<Arc<dyn RoomPersistence>>,
    snapshot_semaphore: Arc<Semaphore>,
    doc: Doc,
    plan_limits: Option<inkroom_core::plans::PlanLimits>,
    highest_persisted_update_id: i64,
    tail_rows: usize,
    tail_bytes: usize,
    object_count: usize,
    estimated_doc_bytes: usize,
    pending_updates: Vec<Bytes>,
    pending_bytes: usize,
    flush_deadline: Option<tokio::time::Instant>,
    persist_retry_attempts: u32,
    persist_retry_until: Option<tokio::time::Instant>,
    compaction_retry_attempts: u32,
    compaction_retry_until: Option<tokio::time::Instant>,
    lifecycle: RoomLifecycle,
    doc_limit_read_only: bool,
    in_flight_persist: Option<tokio::task::JoinHandle<PersistJobOutcome>>,
    dirty_since_checkpoint: bool,
    checkpoint_deadline: Option<tokio::time::Instant>,
    in_flight_checkpoint: Option<tokio::task::JoinHandle<()>>,
    created_at: Instant,
    first_join_recorded: bool,
    connections: HashMap<u32, PeerEntry>,
    next_conn_id: u32,
    presence: RoomPresence,
    presence_scratch: PresenceBatch,
    encode_scratch: BytesMut,
    idle_since: Option<tokio::time::Instant>,
}

impl RoomActor {
    #[expect(clippy::too_many_arguments)]
    fn new(
        board_id: BoardId,
        instance_id: u64,
        handle: RoomHandle,
        cmd_rx: mpsc::Receiver<RoomCommand>,
        config: RoomConfig,
        registry: Arc<RoomRegistry>,
        persistence: Option<Arc<dyn RoomPersistence>>,
        snapshot_semaphore: Arc<Semaphore>,
    ) -> Self {
        // Garbage collection is explicitly enabled (`skip_gc: false`) per ARCHITECTURE.md §8.
        let doc = Doc::with_options(Options {
            skip_gc: false,
            ..Options::default()
        });
        let plan_limits = config.default_plan_limits.clone();
        Self {
            board_id,
            instance_id,
            handle,
            cmd_rx,
            config,
            registry,
            persistence,
            snapshot_semaphore,
            doc,
            plan_limits,
            highest_persisted_update_id: 0,
            tail_rows: 0,
            tail_bytes: 0,
            object_count: 0,
            estimated_doc_bytes: 0,
            pending_updates: Vec::new(),
            pending_bytes: 0,
            flush_deadline: None,
            persist_retry_attempts: 0,
            persist_retry_until: None,
            compaction_retry_attempts: 0,
            compaction_retry_until: None,
            lifecycle: RoomLifecycle::Active,
            doc_limit_read_only: false,
            in_flight_persist: None,
            dirty_since_checkpoint: false,
            checkpoint_deadline: None,
            in_flight_checkpoint: None,
            created_at: Instant::now(),
            first_join_recorded: false,
            connections: HashMap::new(),
            next_conn_id: 1,
            presence: RoomPresence::new(),
            presence_scratch: PresenceBatch::default(),
            encode_scratch: BytesMut::with_capacity(512),
            idle_since: Some(tokio::time::Instant::now()),
        }
    }

    async fn load_initial_state(&mut self) -> Result<(), JoinError> {
        let Some(persistence) = self.persistence.clone() else {
            return Ok(());
        };

        let loaded: LoadedRoomState = match persistence.load_room(self.board_id).await {
            Ok(state) => state,
            Err(PersistenceError::BoardNotFound) => return Err(JoinError::BoardNotFound),
            Err(PersistenceError::Backend(err)) => {
                tracing::error!(board_id = %self.board_id, error = %err, "failed to load room state");
                return Err(JoinError::LoadFailed);
            }
        };

        let plan_limits = loaded.plan_limits.clone();
        let build_result = tokio::task::spawn_blocking(move || build_doc_from_loaded(&loaded))
            .await
            .map_err(|err| {
                tracing::error!(board_id = %self.board_id, error = %err, "room load task panicked");
                JoinError::LoadFailed
            })?;

        let (doc, summary) = match build_result {
            Ok(res) => res,
            Err(err) => {
                tracing::error!(board_id = %self.board_id, error = %err, "failed to rebuild doc from persisted state");
                return Err(JoinError::LoadFailed);
            }
        };

        self.doc = doc;
        self.plan_limits = Some(plan_limits);
        self.highest_persisted_update_id = summary.highest_update_id;
        self.tail_rows = summary.tail_rows;
        self.tail_bytes = summary.tail_bytes;
        self.object_count = summary.object_count;
        self.estimated_doc_bytes = summary.doc_bytes;
        self.doc_limit_read_only = self.exceeds_object_cap();
        Ok(())
    }

    async fn fail_queued_joins(&mut self, err: JoinError) {
        self.registry
            .remove_on_exit(self.board_id, self.instance_id);
        self.cmd_rx.close();
        while let Some(cmd) = self.cmd_rx.recv().await {
            if let RoomCommand::Join { reply, .. } = cmd {
                let _ = reply.send(Err(err));
            }
        }
    }

    async fn run(mut self) {
        if let Err(err) = self.load_initial_state().await {
            self.fail_queued_joins(err).await;
            return;
        }

        let mut presence_interval = tokio::time::interval(self.config.presence_tick);
        presence_interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

        loop {
            let idle_deadline = self
                .idle_since
                .map(|since| since + self.config.idle_timeout);
            let flush_deadline =
                if self.in_flight_persist.is_none() && !self.pending_updates.is_empty() {
                    self.flush_deadline
                } else {
                    None
                };
            let has_presence_work =
                !self.connections.is_empty() && self.presence.has_pending_work();

            tokio::select! {
                biased;

                maybe_cmd = self.cmd_rx.recv() => {
                    let Some(cmd) = maybe_cmd else {
                        break;
                    };
                    if self.handle_command(cmd) {
                        break;
                    }
                }

                join_res = join_handle_opt(&mut self.in_flight_persist), if self.in_flight_persist.is_some() => {
                    self.in_flight_persist = None;
                    if self.handle_persist_outcome(join_res) {
                        break;
                    }
                }

                () = sleep_until_opt(flush_deadline), if flush_deadline.is_some() => {
                    self.start_flush();
                }

                () = sleep_until_opt(self.checkpoint_deadline), if self.checkpoint_deadline.is_some() => {
                    self.checkpoint_deadline = None;
                    if self.dirty_since_checkpoint && self.version_history_enabled() {
                        self.start_auto_checkpoint();
                    }
                }

                _ = join_handle_opt(&mut self.in_flight_checkpoint), if self.in_flight_checkpoint.is_some() => {
                    self.in_flight_checkpoint = None;
                }

                _ = presence_interval.tick(), if has_presence_work => {
                    self.flush_presence_batch();
                }

                () = sleep_until_opt(idle_deadline), if idle_deadline.is_some() => {
                    if self.connections.is_empty() && self.handle_idle_timeout() {
                        tracing::debug!(board_id = %self.board_id, "evicted idle room actor");
                        break;
                    }
                }
            }
        }

        if self.lifecycle == RoomLifecycle::ShuttingDown {
            self.flush_on_shutdown().await;
        }

        self.registry
            .remove_on_exit(self.board_id, self.instance_id);
    }

    /// Returns `true` if the actor should terminate.
    fn handle_command(&mut self, cmd: RoomCommand) -> bool {
        match cmd {
            RoomCommand::Join { identity, reply } => {
                let res = self.handle_join(&identity);
                let _ = reply.send(res);
                false
            }
            RoomCommand::Leave { conn_id } => {
                self.remove_peer(conn_id, None);
                false
            }
            RoomCommand::InboundFrame {
                conn_id,
                frame,
                raw,
            } => {
                self.handle_inbound_frame(conn_id, frame, &raw);
                false
            }
            RoomCommand::MemberChanged { user_id, role } => {
                self.handle_member_changed(user_id, role);
                false
            }
            RoomCommand::DisconnectUser { user_id, reason } => {
                let matching: Vec<u32> = self
                    .connections
                    .iter()
                    .filter(|(_, p)| p.user_id == user_id)
                    .map(|(&id, _)| id)
                    .collect();
                for conn_id in matching {
                    self.remove_peer(conn_id, Some(reason));
                }
                false
            }
            RoomCommand::CloseRoom { reason } => {
                let all: Vec<u32> = self.connections.keys().copied().collect();
                for conn_id in all {
                    self.remove_peer(conn_id, Some(reason));
                }
                true
            }
            RoomCommand::CaptureSnapshot { reply } => {
                let snapshot_v2 = encode_doc_v2(&self.doc);
                let object_count = i32::try_from(self.object_count).unwrap_or(i32::MAX);
                let _ = reply.send((snapshot_v2, object_count));
                false
            }
            RoomCommand::RestoreVersion {
                target_v2,
                detail,
                reply,
            } => {
                let res = self.handle_restore_version(&target_v2, &detail);
                let _ = reply.send(res);
                false
            }
            RoomCommand::Shutdown => {
                self.lifecycle = RoomLifecycle::ShuttingDown;
                self.broadcast_control_and_close(
                    ControlCode::ServerRestarting,
                    "Server is restarting.",
                    CloseReason::ServiceRestart,
                );
                true
            }
        }
    }

    fn allocate_conn_id(&mut self) -> u32 {
        loop {
            let candidate = self.next_conn_id;
            self.next_conn_id = self.next_conn_id.wrapping_add(1).max(1);
            if !self.connections.contains_key(&candidate) {
                return candidate;
            }
        }
    }

    fn handle_join(&mut self, identity: &PeerIdentity) -> Result<PeerSubscription, JoinError> {
        if self.connections.len() >= self.config.max_connections_per_room {
            return Err(JoinError::RoomFull);
        }

        let conn_id = self.allocate_conn_id();
        let (reliable_tx, reliable_rx) = mpsc::channel(self.config.reliable_queue_cap);
        let lossy = LossyQueue::new(self.config.lossy_queue_cap);
        let disconnect = DisconnectSignal::new();
        let strikes = StrikeCounter::new(self.config.max_strikes);

        // Snapshot existing peers & server state vector BEFORE mutating connections/presence.
        self.send_initial_join_frames(&reliable_tx, &lossy, identity.role);

        self.connections.insert(
            conn_id,
            PeerEntry {
                user_id: identity.user_id,
                role: identity.role,
                reliable_tx,
                lossy: Arc::clone(&lossy),
                disconnect: Arc::clone(&disconnect),
                strikes: Arc::clone(&strikes),
            },
        );
        self.presence
            .on_join(conn_id, identity.user_id, &identity.display_name);
        self.idle_since = None;
        self.lifecycle = RoomLifecycle::Active;
        metrics::inc_connections_active();
        if !self.first_join_recorded {
            self.first_join_recorded = true;
            metrics::record_first_join(self.created_at.elapsed());
        }

        Ok(PeerSubscription {
            conn_id,
            board_id: self.board_id,
            role: identity.role,
            reliable_rx,
            lossy_queue: lossy,
            disconnect,
            strikes,
            room: self.handle.clone(),
        })
    }

    fn send_initial_join_frames(
        &self,
        reliable_tx: &mpsc::Sender<Bytes>,
        lossy: &LossyQueue,
        role: Role,
    ) {
        let sv_bytes = {
            let txn = self.doc.transact();
            txn.state_vector().encode_v1()
        };
        let sync_step1 = encode_raw_yjs_frame(FrameType::SyncStep1, &sv_bytes);
        let _ = reliable_tx.try_send(sync_step1);
        metrics::record_frame_out(FrameType::SyncStep1);

        if self.doc_limit_read_only && can(role, Action::EditContent) {
            let limit_frame = Frame::Control(ControlMessage {
                code: ControlCode::LimitReached,
                detail: "Board object limit reached; board is read-only.".to_owned(),
            });
            if let Ok(encoded) = limit_frame.encode(self.config.max_frame_bytes) {
                let _ = reliable_tx.try_send(encoded);
                metrics::record_frame_out(FrameType::Control);
            }
        }

        if let Some(batch) = self.presence.snapshot_for_new_peer()
            && let Ok(encoded) = Frame::PresenceBatch(batch).encode(self.config.max_frame_bytes)
        {
            if lossy.push_drop_oldest(encoded) {
                metrics::record_lossy_drop();
            }
            metrics::record_frame_out(FrameType::PresenceBatch);
        }
    }

    fn handle_member_changed(&mut self, user_id: UserId, new_role: Option<Role>) {
        let Some(role) = new_role else {
            let matching: Vec<u32> = self
                .connections
                .iter()
                .filter(|(_, p)| p.user_id == user_id)
                .map(|(&id, _)| id)
                .collect();
            for conn_id in matching {
                self.remove_peer(conn_id, Some(CloseReason::ForbiddenOrRevoked));
            }
            return;
        };

        let matching: Vec<u32> = self
            .connections
            .iter()
            .filter(|(_, p)| p.user_id == user_id && p.role != role)
            .map(|(&id, _)| id)
            .collect();

        if matching.is_empty() {
            return;
        }

        let detail = format!("Your board role changed to {}.", role.as_str());
        for conn_id in matching {
            if let Some(peer) = self.connections.get_mut(&conn_id) {
                peer.role = role;
            }
            self.send_control_to_peer(conn_id, ControlCode::RoleChanged, &detail);
            if self.doc_limit_read_only && can(role, Action::EditContent) {
                self.send_control_to_peer(
                    conn_id,
                    ControlCode::LimitReached,
                    "Board object limit reached; board is read-only.",
                );
            }
        }
    }

    fn remove_peer(&mut self, conn_id: u32, reason: Option<CloseReason>) {
        if let Some(peer) = self.connections.remove(&conn_id) {
            if let Some(r) = reason {
                peer.disconnect.trigger(r);
            }
            peer.lossy.close();
            metrics::dec_connections_active();
            self.presence.on_leave(conn_id);
            if self.connections.is_empty() {
                self.idle_since = Some(tokio::time::Instant::now());
                if self.dirty_since_checkpoint && self.version_history_enabled() {
                    self.start_auto_checkpoint();
                }
            }
        }
    }

    fn handle_inbound_frame(&mut self, conn_id: u32, frame: Frame, raw: &Bytes) {
        let Some(sender_role) = self.connections.get(&conn_id).map(|p| p.role) else {
            return;
        };

        match frame {
            Frame::SyncStep1(sv_payload) => {
                self.handle_sync_step1(conn_id, &sv_payload);
            }
            Frame::SyncStep2(update_payload) => {
                self.handle_sync_step2(conn_id, sender_role, &update_payload);
            }
            Frame::Update(update_payload) => {
                self.handle_update(conn_id, sender_role, &update_payload, raw);
            }
            Frame::PresenceLocal(presence) => {
                self.handle_presence_local(conn_id, sender_role, presence);
            }
            Frame::LiveStroke(_) => {
                self.handle_live_stroke(conn_id, sender_role, raw);
            }
            Frame::ControlAck(_) => {}
            // Client must never send server-to-client frames (`PresenceBatch`, `Control`).
            Frame::PresenceBatch(_) | Frame::Control(_) => {
                self.record_peer_strike(conn_id);
            }
        }
    }

    fn handle_sync_step1(&mut self, conn_id: u32, sv_payload: &[u8]) {
        let Ok(remote_sv) = decode_yjs_state_vector(sv_payload) else {
            self.record_peer_strike(conn_id);
            return;
        };
        let diff = {
            let txn = self.doc.transact();
            txn.encode_state_as_update_v1(&remote_sv)
        };
        let frame = encode_raw_yjs_frame(FrameType::SyncStep2, &diff);
        self.send_reliable_to_peer(conn_id, frame, FrameType::SyncStep2);
    }

    fn handle_sync_step2(&mut self, conn_id: u32, sender_role: Role, update_payload: &[u8]) {
        // Empty Yjs V1 update (`[0, 0]`) means client had no missing changes to send.
        if update_payload == [0, 0] {
            return;
        }
        self.apply_and_fanout_update(conn_id, sender_role, update_payload, None);
    }

    fn handle_update(
        &mut self,
        conn_id: u32,
        sender_role: Role,
        update_payload: &[u8],
        raw: &Bytes,
    ) {
        self.apply_and_fanout_update(conn_id, sender_role, update_payload, Some(raw));
    }

    fn apply_and_fanout_update(
        &mut self,
        conn_id: u32,
        sender_role: Role,
        update_payload: &[u8],
        raw_update_frame: Option<&Bytes>,
    ) {
        if !can(sender_role, Action::EditContent) {
            metrics::record_viewer_write_dropped();
            self.send_control_to_peer(
                conn_id,
                ControlCode::ReadOnly,
                "Viewers have read-only access to this board.",
            );
            return;
        }
        if self.doc_limit_read_only {
            metrics::record_doc_limit_rejection();
            self.send_control_to_peer(
                conn_id,
                ControlCode::LimitReached,
                "Board object limit reached; board is read-only.",
            );
            return;
        }
        if self.is_persistence_buffer_full() {
            self.send_control_to_peer(
                conn_id,
                ControlCode::ReadOnly,
                "Persistence buffer is full; board is temporarily read-only.",
            );
            return;
        }
        if self.would_exceed_byte_cap(update_payload.len()) {
            metrics::record_doc_limit_rejection();
            self.send_control_to_peer(
                conn_id,
                ControlCode::LimitReached,
                "Document size limit reached for this board's plan.",
            );
            self.remove_peer(conn_id, Some(CloseReason::TooLarge));
            return;
        }

        let Ok(update) = decode_yjs_update(update_payload) else {
            self.record_peer_strike(conn_id);
            return;
        };
        if !self.apply_update(update) {
            self.record_peer_strike(conn_id);
            return;
        }

        if let Some(raw) = raw_update_frame {
            self.enqueue_persist_update(raw.slice(1..));
            self.fanout_reliable_except(conn_id, raw, FrameType::Update);
        } else {
            self.enqueue_persist_update(Bytes::copy_from_slice(update_payload));
            let fanout = encode_raw_yjs_frame(FrameType::Update, update_payload);
            self.fanout_reliable_except(conn_id, &fanout, FrameType::Update);
        }

        if self.exceeds_object_cap() {
            metrics::record_doc_limit_rejection();
            self.doc_limit_read_only = true;
            let limit_frame = Frame::Control(ControlMessage {
                code: ControlCode::LimitReached,
                detail: "Board object limit reached; board is now read-only.".to_owned(),
            });
            if let Ok(encoded) = limit_frame.encode(self.config.max_frame_bytes) {
                let peer_ids: Vec<u32> = self.connections.keys().copied().collect();
                for peer_id in peer_ids {
                    self.send_reliable_to_peer(peer_id, encoded.clone(), FrameType::Control);
                }
            }
            self.remove_peer(conn_id, Some(CloseReason::TooLarge));
        }
    }

    fn exceeds_object_cap(&self) -> bool {
        self.plan_limits
            .as_ref()
            .and_then(|limits| limits.max_objects_per_board)
            .is_some_and(|max| self.object_count > max as usize)
    }

    fn would_exceed_byte_cap(&mut self, incoming_len: usize) -> bool {
        let Some(max_doc_bytes) = self.plan_limits.as_ref().map(|l| l.max_doc_bytes) else {
            return false;
        };
        if incoming_len > max_doc_bytes {
            return true;
        }
        if self.estimated_doc_bytes.saturating_add(incoming_len) <= max_doc_bytes {
            return false;
        }
        // Recompute exact encoded V2 document size before rejecting, in case deletes/GC shrank the doc.
        let actual_doc_bytes = encode_doc_v2(&self.doc).len();
        self.estimated_doc_bytes = actual_doc_bytes;
        actual_doc_bytes.saturating_add(incoming_len) > max_doc_bytes
    }

    fn handle_presence_local(&mut self, conn_id: u32, sender_role: Role, presence: PresenceLocal) {
        if !can(sender_role, Action::SendPresence) {
            return;
        }
        self.presence.on_local_update(conn_id, presence);
    }

    fn handle_live_stroke(&mut self, conn_id: u32, sender_role: Role, raw: &Bytes) {
        if !can(sender_role, Action::EditContent) {
            metrics::record_viewer_write_dropped();
            self.send_control_to_peer(
                conn_id,
                ControlCode::ReadOnly,
                "Viewers have read-only access to this board.",
            );
            return;
        }
        for (&peer_id, peer) in &self.connections {
            if peer_id == conn_id {
                continue;
            }
            if peer.lossy.push_drop_oldest(raw.clone()) {
                metrics::record_lossy_drop();
            }
            metrics::record_frame_out(FrameType::LiveStroke);
        }
    }

    fn apply_update(&mut self, update: yrs::Update) -> bool {
        let start = Instant::now();
        let res = {
            let mut txn = self.doc.transact_mut();
            txn.apply_update(update)
        };
        metrics::record_update_apply(start.elapsed());
        if let Err(err) = res {
            tracing::debug!(board_id = %self.board_id, error = %err, "failed to apply yjs update");
            return false;
        }
        self.object_count = count_doc_objects(&self.doc);
        self.dirty_since_checkpoint = true;
        if self.checkpoint_deadline.is_none() && self.version_history_enabled() {
            self.checkpoint_deadline =
                Some(tokio::time::Instant::now() + self.config.checkpoint_interval);
        }
        true
    }

    fn version_history_enabled(&self) -> bool {
        self.persistence.is_some()
            && self
                .plan_limits
                .as_ref()
                .is_some_and(PlanLimits::has_version_history)
    }

    fn start_auto_checkpoint(&mut self) {
        let Some(persistence) = self.persistence.clone() else {
            return;
        };
        if self.in_flight_checkpoint.is_some() {
            return;
        }
        self.dirty_since_checkpoint = false;
        self.checkpoint_deadline = None;

        let board_id = self.board_id;
        let snapshot_v2 = encode_doc_v2(&self.doc);
        let object_count = i32::try_from(self.object_count).unwrap_or(i32::MAX);

        self.in_flight_checkpoint = Some(tokio::spawn(async move {
            if let Err(err) = persistence
                .save_version_checkpoint(
                    board_id,
                    VersionKind::Auto,
                    None,
                    None,
                    snapshot_v2,
                    object_count,
                )
                .await
            {
                tracing::warn!(board_id = %board_id, error = %err, "auto version checkpoint failed");
            }
        }));
    }

    fn handle_restore_version(
        &mut self,
        target_v2: &[u8],
        detail: &str,
    ) -> Result<RestoreEditResult, PersistenceError> {
        let res = apply_restore_forward_edit(&self.doc, target_v2)?;
        self.object_count = res.new_object_count;
        self.estimated_doc_bytes = res.new_doc_bytes;
        self.doc_limit_read_only = self.exceeds_object_cap();
        self.dirty_since_checkpoint = false;
        self.checkpoint_deadline = None;

        if !res.forward_update_v1.is_empty() && res.forward_update_v1.as_ref() != [0, 0] {
            self.enqueue_persist_update(res.forward_update_v1.clone());
            self.start_flush();
            let update_frame = encode_raw_yjs_frame(FrameType::Update, &res.forward_update_v1);
            let peer_ids: Vec<u32> = self.connections.keys().copied().collect();
            for peer_id in peer_ids {
                self.send_reliable_to_peer(peer_id, update_frame.clone(), FrameType::Update);
            }
        }

        let control_frame = Frame::Control(ControlMessage {
            code: ControlCode::VersionRestored,
            detail: detail.to_owned(),
        });
        if let Ok(encoded) = control_frame.encode(self.config.max_frame_bytes) {
            let peer_ids: Vec<u32> = self.connections.keys().copied().collect();
            for peer_id in peer_ids {
                self.send_reliable_to_peer(peer_id, encoded.clone(), FrameType::Control);
            }
        }

        Ok(res)
    }

    fn is_persistence_buffer_full(&self) -> bool {
        self.persistence.is_some() && self.pending_bytes >= self.config.max_pending_persist_bytes
    }

    fn enqueue_persist_update(&mut self, update_v1: Bytes) {
        self.estimated_doc_bytes = self.estimated_doc_bytes.saturating_add(update_v1.len());
        if self.persistence.is_none() {
            return;
        }
        self.pending_bytes = self.pending_bytes.saturating_add(update_v1.len());
        self.pending_updates.push(update_v1);

        let now = tokio::time::Instant::now();
        let backoff_active = self.persist_retry_until.is_some_and(|until| until > now);
        if self.in_flight_persist.is_none()
            && !backoff_active
            && self.pending_bytes >= self.config.flush_threshold_bytes
        {
            self.start_flush();
        } else if self.flush_deadline.is_none() {
            self.flush_deadline = Some(now + self.config.flush_interval);
        }
    }

    fn start_flush(&mut self) {
        let Some(persistence) = self.persistence.clone() else {
            return;
        };
        if self.in_flight_persist.is_some() || self.pending_updates.is_empty() {
            return;
        }

        let now = tokio::time::Instant::now();
        if let Some(until) = self.persist_retry_until
            && until > now
        {
            self.flush_deadline = Some(until);
            return;
        }

        let batch = std::mem::take(&mut self.pending_updates);
        let batch_bytes = std::mem::take(&mut self.pending_bytes);
        self.flush_deadline = None;

        let board_id = self.board_id;
        let object_count = i32::try_from(self.object_count).unwrap_or(i32::MAX);

        self.in_flight_persist = Some(tokio::spawn(async move {
            let started = Instant::now();
            let batch_for_merge = batch.clone();
            let merged_res =
                tokio::task::spawn_blocking(move || merge_v1_updates_to_v2(&batch_for_merge)).await;
            let result = match merged_res {
                Ok(Ok(merged_v2)) => {
                    let v2_len = merged_v2.len();
                    persistence
                        .append_updates(board_id, merged_v2, object_count)
                        .await
                        .map(|row_id| (row_id, v2_len))
                }
                Ok(Err(codec_err)) => Err(PersistenceError::Backend(format!(
                    "failed to merge v1 updates: {codec_err}"
                ))),
                Err(join_err) => Err(PersistenceError::Backend(format!(
                    "merge task panicked: {join_err}"
                ))),
            };
            PersistJobOutcome::Flush {
                batch,
                batch_bytes,
                elapsed: started.elapsed(),
                result,
            }
        }));
    }

    fn needs_compaction(&self) -> bool {
        self.persistence.is_some()
            && (self.tail_rows > self.config.compaction_tail_rows
                || self.tail_bytes > self.config.compaction_tail_bytes)
    }

    fn needs_final_persist(&self) -> bool {
        self.persistence.is_some() && (self.tail_rows > 0 || !self.pending_updates.is_empty())
    }

    fn compaction_backoff_active(&self) -> bool {
        self.compaction_retry_until
            .is_some_and(|until| until > tokio::time::Instant::now())
    }

    fn persist_backoff_active(&self) -> bool {
        self.persist_retry_until
            .is_some_and(|until| until > tokio::time::Instant::now())
    }

    fn handle_idle_timeout(&mut self) -> bool {
        if self.in_flight_persist.is_some() {
            return false;
        }
        if self.needs_final_persist() {
            self.lifecycle = RoomLifecycle::EvictingWhenClean;
            if !self.compaction_backoff_active() {
                self.start_compaction();
                return false;
            }
            if !self.pending_updates.is_empty() && !self.persist_backoff_active() {
                self.start_flush();
                return false;
            }
            if !self.pending_updates.is_empty() {
                return false;
            }
            // Tail rows are already durable in `board_updates`; allow eviction when blob store is down.
        }
        self.registry
            .try_evict(self.board_id, self.instance_id, &mut self.cmd_rx)
    }

    fn start_compaction(&mut self) {
        let Some(persistence) = self.persistence.clone() else {
            return;
        };
        if self.in_flight_persist.is_some() || self.compaction_backoff_active() {
            return;
        }

        let snapshot_v2 = encode_doc_v2(&self.doc);
        let snapshot_bytes = snapshot_v2.len();
        self.estimated_doc_bytes = snapshot_bytes;

        let pending_included = std::mem::take(&mut self.pending_updates);
        let pending_included_bytes = std::mem::take(&mut self.pending_bytes);
        self.flush_deadline = None;

        let board_id = self.board_id;
        let through_update_id = self.highest_persisted_update_id;
        let rows_compacted = self.tail_rows;
        let bytes_compacted = self.tail_bytes;
        let object_count = i32::try_from(self.object_count).unwrap_or(i32::MAX);
        let size_bytes = i64::try_from(snapshot_bytes).unwrap_or(i64::MAX);

        self.in_flight_persist = Some(tokio::spawn(async move {
            let result = persistence
                .save_snapshot_and_compact(
                    board_id,
                    snapshot_v2,
                    through_update_id,
                    object_count,
                    size_bytes,
                )
                .await;
            PersistJobOutcome::Compaction {
                pending_included,
                pending_included_bytes,
                rows_compacted,
                bytes_compacted,
                snapshot_bytes,
                result,
            }
        }));
    }

    async fn flush_on_shutdown(&mut self) {
        self.cmd_rx.close();

        if let Some(in_flight) = self.in_flight_persist.take() {
            let join_res = in_flight.await;
            let _ = self.handle_persist_outcome(join_res);
        }
        if let Some(in_flight_cp) = self.in_flight_checkpoint.take() {
            let _ = in_flight_cp.await;
        }

        let Some(persistence) = self.persistence.clone() else {
            return;
        };
        if self.dirty_since_checkpoint && self.version_history_enabled() {
            self.dirty_since_checkpoint = false;
            let snapshot_v2 = encode_doc_v2(&self.doc);
            let object_count = i32::try_from(self.object_count).unwrap_or(i32::MAX);
            if let Err(err) = persistence
                .save_version_checkpoint(
                    self.board_id,
                    VersionKind::Auto,
                    None,
                    None,
                    snapshot_v2,
                    object_count,
                )
                .await
            {
                tracing::warn!(board_id = %self.board_id, error = %err, "shutdown auto version checkpoint failed");
            }
        }
        if !self.needs_final_persist() {
            return;
        }

        let _permit = self.snapshot_semaphore.acquire().await;
        let doc = self.doc.clone();
        let snapshot_v2 = match tokio::task::spawn_blocking(move || encode_doc_v2(&doc)).await {
            Ok(bytes) => bytes,
            Err(err) => {
                tracing::error!(board_id = %self.board_id, error = %err, "shutdown snapshot task panicked");
                return;
            }
        };

        let object_count = i32::try_from(self.object_count).unwrap_or(i32::MAX);
        let size_bytes = i64::try_from(snapshot_v2.len()).unwrap_or(i64::MAX);
        let snapshot_len = snapshot_v2.len();

        match persistence
            .save_snapshot_and_compact(
                self.board_id,
                snapshot_v2,
                self.highest_persisted_update_id,
                object_count,
                size_bytes,
            )
            .await
        {
            Ok(()) => {
                self.pending_updates.clear();
                self.pending_bytes = 0;
                self.tail_rows = 0;
                self.tail_bytes = 0;
                metrics::record_snapshot_bytes(snapshot_len);
                metrics::record_room_compaction();
                return;
            }
            Err(PersistenceError::BoardNotFound) => return,
            Err(PersistenceError::Backend(err)) => {
                metrics::record_persist_error();
                tracing::warn!(
                    board_id = %self.board_id,
                    error = %err,
                    "shutdown snapshot failed; falling back to append_updates"
                );
            }
        }

        if !self.pending_updates.is_empty() {
            let batch = std::mem::take(&mut self.pending_updates);
            self.pending_bytes = 0;
            let merged_res =
                tokio::task::spawn_blocking(move || merge_v1_updates_to_v2(&batch)).await;
            if let Ok(Ok(merged_v2)) = merged_res
                && let Err(err) = persistence
                    .append_updates(self.board_id, merged_v2, object_count)
                    .await
            {
                metrics::record_persist_error();
                tracing::error!(board_id = %self.board_id, error = %err, "shutdown fallback append failed");
            }
        }
    }

    /// Returns `true` if the actor should exit (e.g. board deleted or evicted after final flush).
    fn handle_persist_outcome(
        &mut self,
        join_res: Result<PersistJobOutcome, tokio::task::JoinError>,
    ) -> bool {
        let Ok(outcome) = join_res else {
            tracing::error!(board_id = %self.board_id, "persistence background task panicked");
            metrics::record_persist_error();
            return false;
        };

        match outcome {
            PersistJobOutcome::Flush {
                batch,
                batch_bytes,
                elapsed,
                result,
            } => self.handle_flush_outcome(batch, batch_bytes, elapsed, result),
            PersistJobOutcome::Compaction {
                pending_included,
                pending_included_bytes,
                rows_compacted,
                bytes_compacted,
                snapshot_bytes,
                result,
            } => self.handle_compaction_outcome(
                pending_included,
                pending_included_bytes,
                rows_compacted,
                bytes_compacted,
                snapshot_bytes,
                result,
            ),
        }
    }

    fn handle_flush_outcome(
        &mut self,
        mut batch: Vec<Bytes>,
        batch_bytes: usize,
        elapsed: Duration,
        result: Result<(i64, usize), PersistenceError>,
    ) -> bool {
        match result {
            Ok((row_id, v2_len)) => {
                metrics::record_persist_flush(elapsed);
                self.persist_retry_attempts = 0;
                self.persist_retry_until = None;
                self.highest_persisted_update_id = self.highest_persisted_update_id.max(row_id);
                self.tail_rows = self.tail_rows.saturating_add(1);
                self.tail_bytes = self.tail_bytes.saturating_add(v2_len);

                if self.needs_compaction() && !self.compaction_backoff_active() {
                    self.start_compaction();
                } else if self.pending_bytes >= self.config.flush_threshold_bytes {
                    self.start_flush();
                } else if !self.pending_updates.is_empty() {
                    self.flush_deadline =
                        Some(tokio::time::Instant::now() + self.config.flush_interval);
                } else if self.lifecycle == RoomLifecycle::EvictingWhenClean
                    && self.connections.is_empty()
                {
                    return self.registry.try_evict(
                        self.board_id,
                        self.instance_id,
                        &mut self.cmd_rx,
                    );
                }
                false
            }
            Err(PersistenceError::BoardNotFound) => {
                tracing::info!(board_id = %self.board_id, "board deleted during flush; closing room");
                self.close_all_peers(CloseReason::BoardNotFoundOrDeleted);
                true
            }
            Err(PersistenceError::Backend(err)) => {
                metrics::record_persist_error();
                self.persist_retry_attempts = self.persist_retry_attempts.saturating_add(1);
                let backoff = compute_backoff(
                    self.config.persist_retry_base,
                    self.config.persist_retry_max,
                    self.persist_retry_attempts,
                );
                let retry_at = tokio::time::Instant::now() + backoff;
                self.persist_retry_until = Some(retry_at);
                self.flush_deadline = Some(retry_at);

                tracing::warn!(
                    board_id = %self.board_id,
                    attempt = self.persist_retry_attempts,
                    backoff_ms = backoff.as_millis(),
                    error = %err,
                    "write-behind flush failed; retrying with backoff"
                );

                // Prepend failed batch back so no updates are dropped and cap calculation stays exact.
                let newer = std::mem::take(&mut self.pending_updates);
                batch.extend(newer);
                self.pending_updates = batch;
                self.pending_bytes = self.pending_bytes.saturating_add(batch_bytes);
                false
            }
        }
    }

    fn handle_compaction_outcome(
        &mut self,
        mut pending_included: Vec<Bytes>,
        pending_included_bytes: usize,
        rows_compacted: usize,
        bytes_compacted: usize,
        snapshot_bytes: usize,
        result: Result<(), PersistenceError>,
    ) -> bool {
        match result {
            Ok(()) => {
                self.compaction_retry_attempts = 0;
                self.compaction_retry_until = None;
                self.tail_rows = self.tail_rows.saturating_sub(rows_compacted);
                self.tail_bytes = self.tail_bytes.saturating_sub(bytes_compacted);
                metrics::record_snapshot_bytes(snapshot_bytes);
                metrics::record_room_compaction();

                if self.pending_bytes >= self.config.flush_threshold_bytes {
                    self.start_flush();
                } else if !self.pending_updates.is_empty() {
                    self.flush_deadline =
                        Some(tokio::time::Instant::now() + self.config.flush_interval);
                } else if self.lifecycle == RoomLifecycle::EvictingWhenClean
                    && self.connections.is_empty()
                    && !self.needs_final_persist()
                {
                    return self.registry.try_evict(
                        self.board_id,
                        self.instance_id,
                        &mut self.cmd_rx,
                    );
                }
                false
            }
            Err(PersistenceError::BoardNotFound) => {
                tracing::info!(board_id = %self.board_id, "board deleted during compaction; closing room");
                self.close_all_peers(CloseReason::BoardNotFoundOrDeleted);
                true
            }
            Err(PersistenceError::Backend(err)) => {
                metrics::record_persist_error();
                self.compaction_retry_attempts = self.compaction_retry_attempts.saturating_add(1);
                let backoff = compute_backoff(
                    self.config.persist_retry_base,
                    self.config.persist_retry_max,
                    self.compaction_retry_attempts,
                );
                self.compaction_retry_until = Some(tokio::time::Instant::now() + backoff);

                tracing::warn!(
                    board_id = %self.board_id,
                    attempt = self.compaction_retry_attempts,
                    backoff_ms = backoff.as_millis(),
                    error = %err,
                    "snapshot compaction failed; retaining update log and retrying"
                );

                if !pending_included.is_empty() {
                    let newer = std::mem::take(&mut self.pending_updates);
                    pending_included.extend(newer);
                    self.pending_updates = pending_included;
                    self.pending_bytes = self.pending_bytes.saturating_add(pending_included_bytes);
                    if !self.persist_backoff_active() {
                        self.start_flush();
                    }
                } else if self.lifecycle == RoomLifecycle::EvictingWhenClean
                    && self.connections.is_empty()
                    && self.pending_updates.is_empty()
                {
                    return self.registry.try_evict(
                        self.board_id,
                        self.instance_id,
                        &mut self.cmd_rx,
                    );
                }
                false
            }
        }
    }

    fn close_all_peers(&mut self, reason: CloseReason) {
        let all: Vec<u32> = self.connections.keys().copied().collect();
        for conn_id in all {
            self.remove_peer(conn_id, Some(reason));
        }
    }

    fn record_peer_strike(&mut self, conn_id: u32) {
        let reached = self
            .connections
            .get(&conn_id)
            .is_some_and(|p| p.strikes.record_strike());
        if reached {
            self.remove_peer(conn_id, Some(CloseReason::ProtocolError));
        }
    }

    fn send_control_to_peer(&mut self, conn_id: u32, code: ControlCode, detail: &str) {
        let frame = Frame::Control(ControlMessage {
            code,
            detail: detail.to_owned(),
        });
        if let Ok(bytes) = frame.encode(self.config.max_frame_bytes) {
            self.send_reliable_to_peer(conn_id, bytes, FrameType::Control);
        }
    }

    fn send_reliable_to_peer(&mut self, conn_id: u32, frame: Bytes, frame_type: FrameType) {
        let overflowed = match self.connections.get(&conn_id) {
            Some(peer) => match peer.reliable_tx.try_send(frame) {
                Ok(()) => {
                    metrics::record_frame_out(frame_type);
                    false
                }
                Err(_) => true,
            },
            None => false,
        };
        if overflowed {
            metrics::record_backpressure_disconnect();
            self.remove_peer(conn_id, Some(CloseReason::Backpressure));
        }
    }

    fn fanout_reliable_except(
        &mut self,
        sender_conn_id: u32,
        frame: &Bytes,
        frame_type: FrameType,
    ) {
        let mut overflowed = Vec::new();
        let mut delivered = 0_usize;

        for (&peer_id, peer) in &self.connections {
            if peer_id == sender_conn_id {
                continue;
            }
            match peer.reliable_tx.try_send(frame.clone()) {
                Ok(()) => {
                    delivered += 1;
                }
                Err(_) => overflowed.push(peer_id),
            }
        }

        metrics::record_frames_out(frame_type, delivered as u64);
        metrics::record_broadcast_fanout(delivered);

        for slow_id in overflowed {
            metrics::record_backpressure_disconnect();
            self.remove_peer(slow_id, Some(CloseReason::Backpressure));
        }
    }

    fn flush_presence_batch(&mut self) {
        let Some(full_batch) = self.presence.drain_batch() else {
            return;
        };

        let mut shared_encoded: Option<Bytes> = None;
        let mut delivered = 0_u64;

        for (&recipient_id, peer) in &self.connections {
            let mentions_self = full_batch.cursors.iter().any(|c| c.conn_id == recipient_id)
                || full_batch.joins.iter().any(|j| j.conn_id == recipient_id)
                || full_batch.leaves.contains(&recipient_id);

            let frame_bytes = if mentions_self {
                if !RoomPresence::filter_into(&full_batch, recipient_id, &mut self.presence_scratch)
                {
                    continue;
                }
                self.encode_scratch.clear();
                // Encode directly into reusable BytesMut, then split off the encoded slice.
                if crate::protocol::encode_presence_batch_into(
                    &self.presence_scratch,
                    &mut self.encode_scratch,
                    self.config.max_frame_bytes,
                )
                .is_err()
                {
                    continue;
                }
                self.encode_scratch.split().freeze()
            } else {
                if shared_encoded.is_none() {
                    self.encode_scratch.clear();
                    if crate::protocol::encode_presence_batch_into(
                        &full_batch,
                        &mut self.encode_scratch,
                        self.config.max_frame_bytes,
                    )
                    .is_err()
                    {
                        return;
                    }
                    shared_encoded = Some(self.encode_scratch.split().freeze());
                }
                let Some(cached) = shared_encoded.as_ref() else {
                    continue;
                };
                cached.clone()
            };

            if peer.lossy.push_drop_oldest(frame_bytes) {
                metrics::record_lossy_drop();
            }
            delivered += 1;
        }
        metrics::record_frames_out(FrameType::PresenceBatch, delivered);
    }

    fn broadcast_control_and_close(
        &mut self,
        code: ControlCode,
        detail: &str,
        reason: CloseReason,
    ) {
        let encoded = Frame::Control(ControlMessage {
            code,
            detail: detail.to_owned(),
        })
        .encode(self.config.max_frame_bytes)
        .ok();

        let ids: Vec<u32> = self.connections.keys().copied().collect();
        for conn_id in ids {
            if let Some(bytes) = &encoded
                && let Some(peer) = self.connections.get(&conn_id)
                && peer.reliable_tx.try_send(bytes.clone()).is_ok()
            {
                metrics::record_frame_out(FrameType::Control);
            }
            self.remove_peer(conn_id, Some(reason));
        }
    }
}

fn default_snapshot_concurrency() -> usize {
    std::thread::available_parallelism().map_or(4, |n| n.get().clamp(2, 16))
}

fn compute_backoff(base: Duration, max: Duration, attempts: u32) -> Duration {
    let shift = attempts.saturating_sub(1).min(10);
    let multiplier = 1_u32 << shift;
    base.saturating_mul(multiplier).min(max)
}

async fn join_handle_opt<T>(
    handle: &mut Option<tokio::task::JoinHandle<T>>,
) -> Result<T, tokio::task::JoinError> {
    match handle.as_mut() {
        Some(h) => h.await,
        None => std::future::pending().await,
    }
}

async fn sleep_until_opt(deadline: Option<tokio::time::Instant>) {
    match deadline {
        Some(at) => tokio::time::sleep_until(at).await,
        None => std::future::pending().await,
    }
}
