//! Coalesced room presence state and `DESIGN_SYSTEM.md` color assignment (`D-005`, `P10-01`, `P10-03`).
//!
//! Presence state is purely ephemeral in-memory state owned by each `RoomActor` and is never persisted.

use std::collections::HashMap;

use inkroom_core::ids::UserId;

use crate::protocol::{
    MAX_PRESENCE_CURSORS, MAX_PRESENCE_JOINS, MAX_PRESENCE_LEAVES, MAX_PRESENCE_NAME_BYTES,
    PresenceBatch, PresenceCursor, PresenceJoin, PresenceLocal,
};

/// 8 accessible presence colors from `docs/DESIGN_SYSTEM.md` (WCAG >= 3:1 on both canvases).
pub const PRESENCE_COLORS: [&str; 8] = [
    "#e5484d", "#f76b15", "#d6a400", "#30a46c", "#12a594", "#3e63dd", "#8e4ec6", "#d6409f",
];

/// Deterministic 32-bit FNV-1a hash used for `hash(userId) % 8` color assignment.
pub fn fnv1a_32(bytes: &[u8]) -> u32 {
    let mut hash: u32 = 0x811c_9dc5;
    for &b in bytes {
        hash ^= u32::from(b);
        hash = hash.wrapping_mul(0x0100_0193);
    }
    hash
}

/// Assign a canonical `DESIGN_SYSTEM.md` presence color for `user_id` via `hash(userId) % 8`.
pub fn presence_color_for_user(user_id: UserId) -> &'static str {
    let mut buf = [0_u8; uuid::fmt::Hyphenated::LENGTH];
    let lower_uuid = user_id.as_uuid().hyphenated().encode_lower(&mut buf);
    let idx = (fnv1a_32(lower_uuid.as_bytes()) as usize) % PRESENCE_COLORS.len();
    PRESENCE_COLORS[idx]
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct CursorSnapshot {
    x: f32,
    y: f32,
    tool: u8,
    selection_hash: u32,
}

#[derive(Debug, Clone)]
struct PeerPresenceEntry {
    user_id: UserId,
    name: String,
    color: String,
    last_client_seq: Option<u64>,
    cursor: Option<CursorSnapshot>,
    cursor_dirty: bool,
}

/// Per-room coalescing presence table (`P10-01`).
#[derive(Debug, Default)]
pub struct RoomPresence {
    entries: HashMap<u32, PeerPresenceEntry>,
    pending_joins: Vec<PresenceJoin>,
    pending_leaves: Vec<u32>,
    has_dirty_cursor: bool,
}

impl RoomPresence {
    /// Create an empty presence table.
    pub fn new() -> Self {
        Self::default()
    }

    /// Number of currently tracked peer connections.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Returns `true` if no peer connections are tracked.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Build a snapshot of currently present peers and their latest cursors for a newly joined peer.
    pub fn snapshot_for_new_peer(&self) -> Option<PresenceBatch> {
        if self.entries.is_empty() {
            return None;
        }
        let joins: Vec<PresenceJoin> = self
            .entries
            .iter()
            .take(MAX_PRESENCE_JOINS)
            .map(|(&conn_id, entry)| PresenceJoin {
                conn_id,
                user_id: entry.user_id,
                name: entry.name.clone(),
                color: entry.color.clone(),
            })
            .collect();

        let cursors: Vec<PresenceCursor> = self
            .entries
            .iter()
            .filter_map(|(&conn_id, entry)| {
                entry.cursor.map(|c| PresenceCursor {
                    conn_id,
                    x: c.x,
                    y: c.y,
                    tool: c.tool,
                    selection_hash: c.selection_hash,
                })
            })
            .take(MAX_PRESENCE_CURSORS)
            .collect();

        if joins.is_empty() && cursors.is_empty() {
            return None;
        }

        Some(PresenceBatch {
            cursors,
            joins,
            leaves: Vec::new(),
        })
    }

    /// Register a newly joined connection and queue its join announcement for the next tick.
    pub fn on_join(&mut self, conn_id: u32, user_id: UserId, display_name: &str) -> PresenceJoin {
        let name = truncate_utf8(display_name, MAX_PRESENCE_NAME_BYTES);
        let color = presence_color_for_user(user_id).to_owned();
        let join = PresenceJoin {
            conn_id,
            user_id,
            name: name.clone(),
            color: color.clone(),
        };

        self.entries.insert(
            conn_id,
            PeerPresenceEntry {
                user_id,
                name,
                color,
                last_client_seq: None,
                cursor: None,
                cursor_dirty: false,
            },
        );
        // Clear any stale leave with the same wrapped conn_id if reused within one tick.
        self.pending_leaves.retain(|&id| id != conn_id);
        if self.pending_joins.len() < MAX_PRESENCE_JOINS {
            self.pending_joins.push(join.clone());
        }
        join
    }

    /// Remove a disconnected connection, coalescing same-tick join+leave pairs.
    pub fn on_leave(&mut self, conn_id: u32) {
        if self.entries.remove(&conn_id).is_none() {
            return;
        }
        if let Some(pos) = self.pending_joins.iter().position(|j| j.conn_id == conn_id) {
            self.pending_joins.swap_remove(pos);
            return;
        }
        if self.pending_leaves.len() < MAX_PRESENCE_LEAVES
            && !self.pending_leaves.contains(&conn_id)
        {
            self.pending_leaves.push(conn_id);
        }
    }

    /// Record an inbound `PRESENCE_LOCAL` update, enforcing finite coordinates and monotonic `client_seq`.
    ///
    /// Returns `true` if the update updated the peer's coalesced state.
    pub fn on_local_update(&mut self, conn_id: u32, msg: PresenceLocal) -> bool {
        if !msg.x.is_finite() || !msg.y.is_finite() {
            return false;
        }
        let Some(entry) = self.entries.get_mut(&conn_id) else {
            return false;
        };
        if entry
            .last_client_seq
            .is_some_and(|prev| msg.client_seq <= prev)
        {
            return false;
        }
        entry.last_client_seq = Some(msg.client_seq);
        entry.cursor = Some(CursorSnapshot {
            x: msg.x,
            y: msg.y,
            tool: msg.tool,
            selection_hash: msg.selection_hash,
        });
        entry.cursor_dirty = true;
        self.has_dirty_cursor = true;
        true
    }

    /// Returns `true` if any joins, leaves, or dirty cursor updates are pending for the next tick.
    pub fn has_pending_work(&self) -> bool {
        self.has_dirty_cursor || !self.pending_joins.is_empty() || !self.pending_leaves.is_empty()
    }

    /// Drain all coalesced joins, leaves, and dirty cursor positions for the next tick.
    pub fn drain_batch(&mut self) -> Option<PresenceBatch> {
        let mut cursors = Vec::new();
        if self.has_dirty_cursor {
            for (&conn_id, entry) in &mut self.entries {
                if entry.cursor_dirty
                    && let Some(c) = entry.cursor
                {
                    if cursors.len() < MAX_PRESENCE_CURSORS {
                        cursors.push(PresenceCursor {
                            conn_id,
                            x: c.x,
                            y: c.y,
                            tool: c.tool,
                            selection_hash: c.selection_hash,
                        });
                    }
                    entry.cursor_dirty = false;
                }
            }
            self.has_dirty_cursor = false;
        }

        let joins = std::mem::take(&mut self.pending_joins);
        let leaves = std::mem::take(&mut self.pending_leaves);

        if cursors.is_empty() && joins.is_empty() && leaves.is_empty() {
            return None;
        }

        Some(PresenceBatch {
            cursors,
            joins,
            leaves,
        })
    }

    /// Filter a coalesced batch for a specific recipient, omitting its own `conn_id`.
    ///
    /// Returns `None` if nothing remains for `recipient_conn_id`.
    pub fn filter_for_recipient(
        batch: &PresenceBatch,
        recipient_conn_id: u32,
    ) -> Option<PresenceBatch> {
        let cursors: Vec<PresenceCursor> = batch
            .cursors
            .iter()
            .copied()
            .filter(|c| c.conn_id != recipient_conn_id)
            .collect();
        let joins: Vec<PresenceJoin> = batch
            .joins
            .iter()
            .filter(|j| j.conn_id != recipient_conn_id)
            .cloned()
            .collect();
        let leaves: Vec<u32> = batch
            .leaves
            .iter()
            .copied()
            .filter(|&id| id != recipient_conn_id)
            .collect();

        if cursors.is_empty() && joins.is_empty() && leaves.is_empty() {
            return None;
        }

        Some(PresenceBatch {
            cursors,
            joins,
            leaves,
        })
    }

    /// Filter a coalesced batch into a reusable `out` buffer, omitting `recipient_conn_id`.
    ///
    /// Returns `false` if nothing remains for `recipient_conn_id`.
    pub fn filter_into(
        batch: &PresenceBatch,
        recipient_conn_id: u32,
        out: &mut PresenceBatch,
    ) -> bool {
        out.cursors.clear();
        out.cursors.extend(
            batch
                .cursors
                .iter()
                .copied()
                .filter(|c| c.conn_id != recipient_conn_id),
        );
        out.joins.clear();
        out.joins.extend(
            batch
                .joins
                .iter()
                .filter(|j| j.conn_id != recipient_conn_id)
                .cloned(),
        );
        out.leaves.clear();
        out.leaves.extend(
            batch
                .leaves
                .iter()
                .copied()
                .filter(|&id| id != recipient_conn_id),
        );
        !(out.cursors.is_empty() && out.joins.is_empty() && out.leaves.is_empty())
    }
}

fn truncate_utf8(input: &str, max_bytes: usize) -> String {
    if input.len() <= max_bytes {
        return input.to_owned();
    }
    let mut end = max_bytes;
    while end > 0 && !input.is_char_boundary(end) {
        end -= 1;
    }
    input[..end].to_owned()
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use std::collections::HashSet;

    use proptest::prelude::*;
    use uuid::Uuid;

    use super::*;

    #[test]
    fn presence_color_uses_design_system_palette_by_user_hash() {
        let palette: HashSet<&str> = PRESENCE_COLORS.iter().copied().collect();
        let mut seen = HashSet::new();
        for i in 0..64_u128 {
            let uid = UserId::from_uuid(Uuid::from_u128(
                0x0193_0000_0000_7000_8000_0000_0000_0000 + i,
            ));
            let color = presence_color_for_user(uid);
            assert!(palette.contains(color));
            assert_eq!(color, presence_color_for_user(uid));
            seen.insert(color);
        }
        assert!(seen.len() > 1);
    }

    #[test]
    fn coalesces_same_tick_join_and_leave_and_rejects_stale_client_seq() {
        let mut presence = RoomPresence::new();
        let u1 = UserId::new_v7();
        let u2 = UserId::new_v7();

        presence.on_join(1, u1, "Alice");
        assert!(presence.on_local_update(
            1,
            PresenceLocal {
                client_seq: 5,
                x: 100.0,
                y: 200.0,
                tool: 1,
                selection_hash: 42,
            },
        ));
        // Out-of-order / duplicate sequence ignored
        assert!(!presence.on_local_update(
            1,
            PresenceLocal {
                client_seq: 5,
                x: 999.0,
                y: 999.0,
                tool: 2,
                selection_hash: 0,
            },
        ));
        assert!(!presence.on_local_update(
            1,
            PresenceLocal {
                client_seq: 4,
                x: 999.0,
                y: 999.0,
                tool: 2,
                selection_hash: 0,
            },
        ));
        // Non-finite float rejected
        assert!(!presence.on_local_update(
            1,
            PresenceLocal {
                client_seq: 6,
                x: f32::NAN,
                y: 10.0,
                tool: 0,
                selection_hash: 0,
            },
        ));

        // Peer 2 joins and leaves before the tick drains -> no phantom join/leave
        presence.on_join(2, u2, "Bob");
        presence.on_leave(2);

        let batch = presence.drain_batch().expect("peer 1 batch");
        assert_eq!(batch.joins.len(), 1);
        assert_eq!(batch.joins[0].conn_id, 1);
        assert_eq!(batch.leaves, [] as [u32; 0]);
        assert_eq!(batch.cursors.len(), 1);
        assert_eq!(batch.cursors[0].x, 100.0);
        assert_eq!(batch.cursors[0].y, 200.0);
        assert_eq!(batch.cursors[0].selection_hash, 42);

        // Next tick with no updates emits nothing
        assert!(presence.drain_batch().is_none());
    }

    #[derive(Debug, Clone)]
    enum Op {
        Join(u8, u128),
        Move(u8, u64, f32, f32, u8, u32),
        Leave(u8),
        Tick,
    }

    fn arb_op() -> impl Strategy<Value = Op> {
        let conn = 1_u8..=8;
        let finite = -10_000.0_f32..10_000.0_f32;
        prop_oneof![
            (conn.clone(), any::<u128>()).prop_map(|(c, u)| Op::Join(c, u)),
            (
                conn.clone(),
                0_u64..1000,
                finite.clone(),
                finite,
                any::<u8>(),
                any::<u32>()
            )
                .prop_map(|(c, seq, x, y, tool, sel)| Op::Move(c, seq, x, y, tool, sel)),
            conn.prop_map(Op::Leave),
            Just(Op::Tick),
        ]
    }

    proptest! {
        #[test]
        fn coalescing_emits_at_most_one_latest_cursor_per_conn_and_bounded_counts(
            ops in prop::collection::vec(arb_op(), 1..120)
        ) {
            let mut presence = RoomPresence::new();
            let mut expected_latest: HashMap<u32, (u64, f32, f32, u8, u32)> = HashMap::new();
            let mut active_conns: HashSet<u32> = HashSet::new();

            for op in ops {
                match op {
                    Op::Join(c, raw_uid) => {
                        let cid = u32::from(c);
                        if active_conns.insert(cid) {
                            let uid = UserId::from_uuid(Uuid::from_u128(raw_uid));
                            presence.on_join(cid, uid, "Peer");
                            expected_latest.remove(&cid);
                        }
                    }
                    Op::Move(c, seq, x, y, tool, sel) => {
                        let cid = u32::from(c);
                        let local = PresenceLocal {
                            client_seq: seq,
                            x,
                            y,
                            tool,
                            selection_hash: sel,
                        };
                        let applied = presence.on_local_update(cid, local);
                        if active_conns.contains(&cid) {
                            let prev_seq = expected_latest.get(&cid).map(|v| v.0);
                            if prev_seq.is_none_or(|p| seq > p) {
                                prop_assert!(applied);
                                expected_latest.insert(cid, (seq, x, y, tool, sel));
                            } else {
                                prop_assert!(!applied);
                            }
                        } else {
                            prop_assert!(!applied);
                        }
                    }
                    Op::Leave(c) => {
                        let cid = u32::from(c);
                        active_conns.remove(&cid);
                        expected_latest.remove(&cid);
                        presence.on_leave(cid);
                    }
                    Op::Tick => {
                        if let Some(batch) = presence.drain_batch() {
                            prop_assert!(batch.cursors.len() <= MAX_PRESENCE_CURSORS);
                            prop_assert!(batch.joins.len() <= MAX_PRESENCE_JOINS);
                            prop_assert!(batch.leaves.len() <= MAX_PRESENCE_LEAVES);

                            let mut seen_cursors = HashSet::new();
                            for cur in &batch.cursors {
                                prop_assert!(seen_cursors.insert(cur.conn_id));
                                prop_assert!(cur.x.is_finite() && cur.y.is_finite());
                                let exp = expected_latest.get(&cur.conn_id).expect("active cursor");
                                prop_assert_eq!(cur.x.to_bits(), exp.1.to_bits());
                                prop_assert_eq!(cur.y.to_bits(), exp.2.to_bits());
                                prop_assert_eq!(cur.tool, exp.3);
                                prop_assert_eq!(cur.selection_hash, exp.4);
                            }

                            let join_ids: HashSet<u32> =
                                batch.joins.iter().map(|j| j.conn_id).collect();
                            let leave_ids: HashSet<u32> =
                                batch.leaves.iter().copied().collect();
                            // Coalescing guarantees no conn_id appears in both joins and leaves of the same batch.
                            prop_assert!(join_ids.is_disjoint(&leave_ids));
                        }
                        prop_assert!(!presence.has_pending_work());
                    }
                }
            }
        }
    }
}
