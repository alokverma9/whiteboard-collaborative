//! Postgres repositories, migrations runner, and object storage adapter for Inkroom.

#![forbid(unsafe_code)]

pub mod error;
pub mod pool;
pub mod repos;

pub use error::StoreError;
pub use pool::{
    MIGRATOR, PoolConfig, check_health, connect_pool, connect_pool_lazy, run_migrations,
};
pub use repos::{
    boards::{
        AuthorizedBoardContext, Board, BoardCursor, BoardPage, BoardRepo, BoardScope,
        BoardWithRole, CreateBoard,
    },
    members::{BoardMember, BoardMemberProfile, MemberRepo, RemoveMemberOutcome},
    share_links::{CreateShareLink, RedeemShareLinkOutcome, ShareLink, ShareLinkRepo},
    users::{UpsertUser, User, UserRepo},
};
pub use sqlx::PgPool;
