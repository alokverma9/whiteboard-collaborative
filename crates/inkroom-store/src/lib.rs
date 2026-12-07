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
    boards::{Board, BoardRepo, BoardWithRole, CreateBoard},
    members::{BoardMember, BoardMemberProfile, MemberRepo},
    users::{UpsertUser, User, UserRepo},
};
pub use sqlx::PgPool;
