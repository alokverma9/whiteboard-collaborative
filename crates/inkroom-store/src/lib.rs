//! Postgres repositories, migrations runner, and object storage adapter for Inkroom.

#![forbid(unsafe_code)]

pub mod blob;
pub mod error;
pub mod pool;
pub mod repos;

pub use blob::{BlobStore, snapshot_key, version_key};
pub use error::StoreError;
pub use pool::{
    MIGRATOR, PoolConfig, check_health, connect_pool, connect_pool_lazy, run_migrations,
};
pub use repos::{
    audit_log::{AuditLogEntry, AuditLogPage, AuditLogRepo},
    billing::{BillingAccount, BillingRepo},
    board_updates::{BoardPersistenceState, BoardUpdateRow, BoardUpdatesRepo},
    board_versions::{BoardVersion, BoardVersionRepo, CreateBoardVersion},
    boards::{
        AuthorizedBoardContext, Board, BoardCursor, BoardPage, BoardRepo, BoardScope,
        BoardWithRole, CreateBoard,
    },
    members::{BoardMember, BoardMemberProfile, MemberRepo, RemoveMemberOutcome},
    share_links::{CreateShareLink, RedeemShareLinkOutcome, ShareLink, ShareLinkRepo},
    users::{UpsertUser, User, UserRepo},
    workspaces::{
        RemoveWorkspaceMemberOutcome, Workspace, WorkspaceMemberProfile, WorkspaceRepo,
        WorkspaceWithRole,
    },
};
pub use sqlx::PgPool;
