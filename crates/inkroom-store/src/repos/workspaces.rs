//! Workspace and workspace membership repository (`workspaces`, `workspace_members`).

use inkroom_core::{
    ids::{UserId, WorkspaceId},
    plans::PlanTier,
    workspace::{WorkspaceRole, normalize_workspace_name, normalize_workspace_slug},
};
use sqlx::{PgExecutor, PgPool};
use time::OffsetDateTime;
use uuid::Uuid;

use crate::error::StoreError;

/// Domain workspace record mapped from `workspaces`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Workspace {
    /// Internal `UUIDv7` primary key.
    pub id: WorkspaceId,
    /// Display name (1–120 chars).
    pub name: String,
    /// Unique URL slug (1–64 ASCII chars).
    pub slug: String,
    /// Workspace creator/owner (`users.id`).
    pub owner_id: UserId,
    /// Active subscription plan for the workspace.
    pub plan: PlanTier,
    /// Creation timestamp (UTC).
    pub created_at: OffsetDateTime,
    /// Last update timestamp (UTC).
    pub updated_at: OffsetDateTime,
}

/// Workspace coupled with the caller's role and member count.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkspaceWithRole {
    /// Workspace metadata.
    pub workspace: Workspace,
    /// Caller's role in the workspace.
    pub role: WorkspaceRole,
    /// Total number of members in the workspace.
    pub member_count: i64,
}

/// Workspace member record joined with public user profile fields.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkspaceMemberProfile {
    /// Member user ID.
    pub user_id: UserId,
    /// Member display name.
    pub display_name: String,
    /// Optional member avatar URL.
    pub avatar_url: Option<String>,
    /// Assigned workspace role.
    pub role: WorkspaceRole,
    /// Membership creation timestamp (UTC).
    pub created_at: OffsetDateTime,
}

/// Outcome of removing a member from a workspace.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RemoveWorkspaceMemberOutcome {
    /// Member was removed.
    Removed,
    /// Member was not in the workspace.
    NotFound,
    /// Target user is the workspace owner and cannot be removed.
    CannotRemoveOwner,
}

struct RawWorkspaceWithRoleRow {
    id: Uuid,
    name: String,
    slug: String,
    owner_id: Uuid,
    plan: String,
    created_at: OffsetDateTime,
    updated_at: OffsetDateTime,
    role: String,
    member_count: i64,
}

impl TryFrom<RawWorkspaceWithRoleRow> for WorkspaceWithRole {
    type Error = StoreError;

    fn try_from(row: RawWorkspaceWithRoleRow) -> Result<Self, Self::Error> {
        Ok(Self {
            workspace: Workspace {
                id: WorkspaceId::from_uuid(row.id),
                name: row.name,
                slug: row.slug,
                owner_id: UserId::from_uuid(row.owner_id),
                plan: row.plan.parse()?,
                created_at: row.created_at,
                updated_at: row.updated_at,
            },
            role: row.role.parse()?,
            member_count: row.member_count,
        })
    }
}

struct RawWorkspaceMemberRow {
    user_id: Uuid,
    display_name: String,
    avatar_url: Option<String>,
    role: String,
    created_at: OffsetDateTime,
}

impl TryFrom<RawWorkspaceMemberRow> for WorkspaceMemberProfile {
    type Error = StoreError;

    fn try_from(row: RawWorkspaceMemberRow) -> Result<Self, Self::Error> {
        Ok(Self {
            user_id: UserId::from_uuid(row.user_id),
            display_name: row.display_name,
            avatar_url: row.avatar_url,
            role: row.role.parse()?,
            created_at: row.created_at,
        })
    }
}

/// Explicit queries for `workspaces` and `workspace_members`.
pub struct WorkspaceRepo;

impl WorkspaceRepo {
    /// Create a workspace and atomically add `owner_id` as an `admin`.
    pub async fn create(
        pool: &PgPool,
        owner_id: UserId,
        raw_name: &str,
        raw_slug: &str,
        plan: PlanTier,
    ) -> Result<WorkspaceWithRole, StoreError> {
        let name = normalize_workspace_name(raw_name)?;
        let slug = normalize_workspace_slug(raw_slug).map_err(|err| StoreError::InvalidInput {
            field: "slug",
            reason: err.to_string(),
        })?;
        let workspace_id = WorkspaceId::new_v7();

        let mut tx = pool.begin().await?;

        let row = sqlx::query!(
            r#"
            INSERT INTO workspaces (id, name, slug, owner_id, plan)
            VALUES ($1, $2, $3, $4, $5)
            RETURNING id, name, slug, owner_id, plan, created_at, updated_at
            "#,
            workspace_id.as_uuid(),
            name,
            slug,
            owner_id.as_uuid(),
            plan.as_str(),
        )
        .fetch_one(&mut *tx)
        .await?;

        sqlx::query!(
            r#"
            INSERT INTO workspace_members (workspace_id, user_id, role)
            VALUES ($1, $2, 'admin')
            "#,
            workspace_id.as_uuid(),
            owner_id.as_uuid(),
        )
        .execute(&mut *tx)
        .await?;

        tx.commit().await?;

        Ok(WorkspaceWithRole {
            workspace: Workspace {
                id: WorkspaceId::from_uuid(row.id),
                name: row.name,
                slug: row.slug,
                owner_id: UserId::from_uuid(row.owner_id),
                plan: row.plan.parse()?,
                created_at: row.created_at,
                updated_at: row.updated_at,
            },
            role: WorkspaceRole::Admin,
            member_count: 1,
        })
    }

    /// List all workspaces where `user_id` is a member.
    pub async fn list_for_user<'e, E>(
        executor: E,
        user_id: UserId,
    ) -> Result<Vec<WorkspaceWithRole>, StoreError>
    where
        E: PgExecutor<'e>,
    {
        let rows = sqlx::query_as!(
            RawWorkspaceWithRoleRow,
            r#"
            SELECT
                w.id,
                w.name,
                w.slug,
                w.owner_id,
                w.plan,
                w.created_at,
                w.updated_at,
                m.role,
                (SELECT COUNT(*) FROM workspace_members mc WHERE mc.workspace_id = w.id)::bigint AS "member_count!"
            FROM workspaces w
            INNER JOIN workspace_members m ON m.workspace_id = w.id
            WHERE m.user_id = $1
            ORDER BY w.created_at DESC
            "#,
            user_id.as_uuid(),
        )
        .fetch_all(executor)
        .await?;

        rows.into_iter().map(WorkspaceWithRole::try_from).collect()
    }

    /// Find a workspace by ID if `user_id` is a member.
    pub async fn find_for_user<'e, E>(
        executor: E,
        workspace_id: WorkspaceId,
        user_id: UserId,
    ) -> Result<Option<WorkspaceWithRole>, StoreError>
    where
        E: PgExecutor<'e>,
    {
        let row = sqlx::query_as!(
            RawWorkspaceWithRoleRow,
            r#"
            SELECT
                w.id,
                w.name,
                w.slug,
                w.owner_id,
                w.plan,
                w.created_at,
                w.updated_at,
                m.role,
                (SELECT COUNT(*) FROM workspace_members mc WHERE mc.workspace_id = w.id)::bigint AS "member_count!"
            FROM workspaces w
            INNER JOIN workspace_members m ON m.workspace_id = w.id
            WHERE w.id = $1 AND m.user_id = $2
            "#,
            workspace_id.as_uuid(),
            user_id.as_uuid(),
        )
        .fetch_optional(executor)
        .await?;

        row.map(WorkspaceWithRole::try_from).transpose()
    }

    /// List all members of `workspace_id`.
    pub async fn list_members<'e, E>(
        executor: E,
        workspace_id: WorkspaceId,
    ) -> Result<Vec<WorkspaceMemberProfile>, StoreError>
    where
        E: PgExecutor<'e>,
    {
        let rows = sqlx::query_as!(
            RawWorkspaceMemberRow,
            r#"
            SELECT
                u.id AS user_id,
                u.display_name,
                u.avatar_url,
                m.role,
                m.created_at
            FROM workspace_members m
            INNER JOIN users u ON u.id = m.user_id
            WHERE m.workspace_id = $1
              AND u.deleted_at IS NULL
            ORDER BY m.created_at ASC
            "#,
            workspace_id.as_uuid(),
        )
        .fetch_all(executor)
        .await?;

        rows.into_iter()
            .map(WorkspaceMemberProfile::try_from)
            .collect()
    }

    /// Add or update a workspace member's role.
    pub async fn upsert_member<'e, E>(
        executor: E,
        workspace_id: WorkspaceId,
        user_id: UserId,
        role: WorkspaceRole,
    ) -> Result<(), StoreError>
    where
        E: PgExecutor<'e>,
    {
        sqlx::query!(
            r#"
            INSERT INTO workspace_members (workspace_id, user_id, role)
            VALUES ($1, $2, $3)
            ON CONFLICT (workspace_id, user_id)
            DO UPDATE SET role = EXCLUDED.role
            "#,
            workspace_id.as_uuid(),
            user_id.as_uuid(),
            role.as_str(),
        )
        .execute(executor)
        .await?;
        Ok(())
    }

    /// Remove a member from `workspace_id`, preventing removal of the workspace owner.
    pub async fn remove_member(
        pool: &PgPool,
        workspace_id: WorkspaceId,
        target_user_id: UserId,
    ) -> Result<RemoveWorkspaceMemberOutcome, StoreError> {
        let owner = sqlx::query_scalar!(
            r#"
            SELECT owner_id FROM workspaces WHERE id = $1
            "#,
            workspace_id.as_uuid(),
        )
        .fetch_optional(pool)
        .await?;

        let Some(owner_id) = owner else {
            return Ok(RemoveWorkspaceMemberOutcome::NotFound);
        };
        if owner_id == target_user_id.as_uuid() {
            return Ok(RemoveWorkspaceMemberOutcome::CannotRemoveOwner);
        }

        let res = sqlx::query!(
            r#"
            DELETE FROM workspace_members
            WHERE workspace_id = $1 AND user_id = $2
            "#,
            workspace_id.as_uuid(),
            target_user_id.as_uuid(),
        )
        .execute(pool)
        .await?;

        if res.rows_affected() == 0 {
            Ok(RemoveWorkspaceMemberOutcome::NotFound)
        } else {
            Ok(RemoveWorkspaceMemberOutcome::Removed)
        }
    }
}
