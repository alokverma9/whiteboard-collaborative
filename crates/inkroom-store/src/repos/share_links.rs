//! Share link repository (`share_links` table).

use inkroom_core::{
    board::{CollaboratorRole, Role},
    ids::{BoardId, ShareLinkId, UserId},
    plans::{PlanTier, effective_plan},
};
use sqlx::{PgConnection, PgExecutor, PgPool};
use subtle::ConstantTimeEq;
use time::OffsetDateTime;
use uuid::Uuid;

use crate::{
    error::StoreError,
    repos::boards::{BoardRepo, BoardWithRole},
};

/// Metadata record for a share link (`share_links`).
///
/// Plaintext tokens are never persisted, and `token_hash` is intentionally omitted from this struct.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShareLink {
    /// Share link `UUIDv7` primary key.
    pub id: ShareLinkId,
    /// Target board ID.
    pub board_id: BoardId,
    /// Role granted upon redemption (`editor` or `viewer`).
    pub role: CollaboratorRole,
    /// Optional expiration timestamp (UTC).
    pub expires_at: Option<OffsetDateTime>,
    /// Optional maximum number of redemptions.
    pub max_uses: Option<i32>,
    /// Current redemption count.
    pub uses: i32,
    /// User who created the link.
    pub created_by: UserId,
    /// Creation timestamp (UTC).
    pub created_at: OffsetDateTime,
    /// Revocation timestamp (UTC), if revoked.
    pub revoked_at: Option<OffsetDateTime>,
}

/// Input parameters for creating a share link.
#[derive(Debug, Clone)]
pub struct CreateShareLink {
    /// Target board ID.
    pub board_id: BoardId,
    /// SHA-256 digest of the 256-bit random token.
    pub token_hash: [u8; 32],
    /// Role granted when redeemed (`editor` or `viewer`).
    pub role: CollaboratorRole,
    /// Optional expiration timestamp (UTC).
    pub expires_at: Option<OffsetDateTime>,
    /// Optional maximum redemption count (`>= 1`).
    pub max_uses: Option<i32>,
    /// User creating the link.
    pub created_by: UserId,
}

/// Outcome of attempting to redeem a share-link token.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RedeemShareLinkOutcome {
    /// Caller joined (or already holds >= link role on) the board.
    Joined(BoardWithRole),
    /// Token is invalid, expired, revoked, exhausted, or belongs to a deleted board.
    ///
    /// All failure reasons map to this single variant to prevent existence/state oracles (`S-12`).
    InvalidOrUnavailable,
    /// Link was valid, but adding a new member would exceed the board's collaborator limit.
    CollaboratorLimitReached,
}

struct RawShareLinkRow {
    id: Uuid,
    board_id: Uuid,
    role: String,
    expires_at: Option<OffsetDateTime>,
    max_uses: Option<i32>,
    uses: i32,
    created_by: Uuid,
    created_at: OffsetDateTime,
    revoked_at: Option<OffsetDateTime>,
}

impl TryFrom<RawShareLinkRow> for ShareLink {
    type Error = StoreError;

    fn try_from(row: RawShareLinkRow) -> Result<Self, Self::Error> {
        let parsed_role = match row.role.parse::<Role>()? {
            Role::Viewer => CollaboratorRole::Viewer,
            Role::Editor => CollaboratorRole::Editor,
            Role::Owner => {
                return Err(StoreError::InvalidInput {
                    field: "role",
                    reason: "share link cannot grant owner role".to_owned(),
                });
            }
        };

        Ok(Self {
            id: ShareLinkId::from_uuid(row.id),
            board_id: BoardId::from_uuid(row.board_id),
            role: parsed_role,
            expires_at: row.expires_at,
            max_uses: row.max_uses,
            uses: row.uses,
            created_by: UserId::from_uuid(row.created_by),
            created_at: row.created_at,
            revoked_at: row.revoked_at,
        })
    }
}

struct RawRedeemLookupRow {
    link_id: Uuid,
    board_id: Uuid,
    token_hash: Vec<u8>,
    link_role: String,
    expires_at: Option<OffsetDateTime>,
    max_uses: Option<i32>,
    uses: i32,
    created_by: Uuid,
    revoked_at: Option<OffsetDateTime>,
    board_deleted_at: Option<OffsetDateTime>,
    owner_plan: String,
    owner_deleted_at: Option<OffsetDateTime>,
}

/// Explicit queries for the `share_links` table.
pub struct ShareLinkRepo;

impl ShareLinkRepo {
    /// Persist a new share link whose `token_hash` is the SHA-256 digest of the raw token.
    pub async fn create<'e, E>(executor: E, input: CreateShareLink) -> Result<ShareLink, StoreError>
    where
        E: PgExecutor<'e>,
    {
        if let Some(max) = input.max_uses
            && max < 1
        {
            return Err(StoreError::InvalidInput {
                field: "max_uses",
                reason: "must be at least 1".to_owned(),
            });
        }

        let id = ShareLinkId::new_v7();
        let row = sqlx::query_as!(
            RawShareLinkRow,
            r#"
            INSERT INTO share_links (id, board_id, token_hash, role, expires_at, max_uses, created_by)
            VALUES ($1, $2, $3, $4, $5, $6, $7)
            RETURNING id, board_id, role, expires_at, max_uses, uses, created_by, created_at, revoked_at
            "#,
            id.as_uuid(),
            input.board_id.as_uuid(),
            input.token_hash.as_slice(),
            input.role.as_str(),
            input.expires_at,
            input.max_uses,
            input.created_by.as_uuid(),
        )
        .fetch_one(executor)
        .await?;

        row.try_into()
    }

    /// List all share-link metadata rows for a board (never includes token hashes).
    pub async fn list_for_board<'e, E>(
        executor: E,
        board_id: BoardId,
    ) -> Result<Vec<ShareLink>, StoreError>
    where
        E: PgExecutor<'e>,
    {
        let rows = sqlx::query_as!(
            RawShareLinkRow,
            r#"
            SELECT id, board_id, role, expires_at, max_uses, uses, created_by, created_at, revoked_at
            FROM share_links
            WHERE board_id = $1
            ORDER BY created_at DESC, id DESC
            "#,
            board_id.as_uuid(),
        )
        .fetch_all(executor)
        .await?;

        rows.into_iter().map(ShareLink::try_from).collect()
    }

    /// Revoke a share link scoped to `board_id`, returning `true` if a matching link existed.
    pub async fn revoke<'e, E>(
        executor: E,
        board_id: BoardId,
        link_id: ShareLinkId,
    ) -> Result<bool, StoreError>
    where
        E: PgExecutor<'e>,
    {
        let res = sqlx::query!(
            r#"
            UPDATE share_links
            SET revoked_at = COALESCE(revoked_at, now())
            WHERE id = $1 AND board_id = $2
            "#,
            link_id.as_uuid(),
            board_id.as_uuid(),
        )
        .execute(executor)
        .await?;

        Ok(res.rows_affected() > 0)
    }

    /// Redeem a share link by SHA-256 `token_hash`, enforcing expiry, revocation, `max_uses`,
    /// constant-time digest verification (`S-12`), and the board's collaborator limit.
    pub async fn redeem(
        pool: &PgPool,
        token_hash: [u8; 32],
        redeemer_id: UserId,
    ) -> Result<RedeemShareLinkOutcome, StoreError> {
        let mut tx = pool.begin().await?;

        let Some(link) = fetch_link_for_update(&mut tx, token_hash).await? else {
            return Ok(RedeemShareLinkOutcome::InvalidOrUnavailable);
        };

        if !is_link_redeemable(&link, token_hash) {
            return Ok(RedeemShareLinkOutcome::InvalidOrUnavailable);
        }

        let link_role: Role = link.link_role.parse()?;
        if matches!(link_role, Role::Owner) || !lock_active_board(&mut tx, link.board_id).await? {
            return Ok(RedeemShareLinkOutcome::InvalidOrUnavailable);
        }

        if let Some(early) = apply_redeem_membership(&mut tx, &link, link_role, redeemer_id).await?
        {
            return Ok(early);
        }

        let board_id = BoardId::from_uuid(link.board_id);
        let joined = BoardRepo::find_for_member(&mut *tx, board_id, redeemer_id)
            .await?
            .ok_or(StoreError::NotFound)?;

        tx.commit().await?;
        Ok(RedeemShareLinkOutcome::Joined(joined))
    }
}

async fn fetch_link_for_update(
    conn: &mut PgConnection,
    token_hash: [u8; 32],
) -> Result<Option<RawRedeemLookupRow>, StoreError> {
    let row = sqlx::query_as!(
        RawRedeemLookupRow,
        r#"
        SELECT
            l.id AS link_id,
            l.board_id,
            l.token_hash,
            l.role AS link_role,
            l.expires_at,
            l.max_uses,
            l.uses,
            l.created_by,
            l.revoked_at,
            b.deleted_at AS board_deleted_at,
            owner.plan AS owner_plan,
            owner.deleted_at AS owner_deleted_at
        FROM share_links l
        INNER JOIN boards b ON b.id = l.board_id
        INNER JOIN users owner ON owner.id = b.owner_id
        WHERE l.token_hash = $1
        FOR UPDATE OF l
        "#,
        token_hash.as_slice(),
    )
    .fetch_optional(conn)
    .await?;
    Ok(row)
}

fn is_link_redeemable(link: &RawRedeemLookupRow, token_hash: [u8; 32]) -> bool {
    let digest_matches = bool::from(link.token_hash.as_slice().ct_eq(&token_hash));
    let now = OffsetDateTime::now_utc();
    let expired = link.expires_at.is_some_and(|exp| exp <= now);
    let exhausted = link.max_uses.is_some_and(|max| link.uses >= max);

    digest_matches
        && link.revoked_at.is_none()
        && link.board_deleted_at.is_none()
        && link.owner_deleted_at.is_none()
        && !expired
        && !exhausted
}

async fn lock_active_board(conn: &mut PgConnection, board_id: Uuid) -> Result<bool, StoreError> {
    let row = sqlx::query_scalar!(
        r#"
        SELECT id
        FROM boards
        WHERE id = $1 AND deleted_at IS NULL
        FOR UPDATE
        "#,
        board_id,
    )
    .fetch_optional(conn)
    .await?;
    Ok(row.is_some())
}

async fn apply_redeem_membership(
    conn: &mut PgConnection,
    link: &RawRedeemLookupRow,
    link_role: Role,
    redeemer_id: UserId,
) -> Result<Option<RedeemShareLinkOutcome>, StoreError> {
    let existing_role_str = sqlx::query_scalar!(
        r#"
        SELECT role
        FROM board_members
        WHERE board_id = $1 AND user_id = $2
        "#,
        link.board_id,
        redeemer_id.as_uuid(),
    )
    .fetch_optional(&mut *conn)
    .await?;

    if let Some(existing_str) = existing_role_str {
        let existing_role: Role = existing_str.parse()?;
        if !existing_role.is_at_least(link_role) {
            sqlx::query!(
                r#"
                UPDATE board_members
                SET role = $3
                WHERE board_id = $1 AND user_id = $2 AND role <> 'owner'
                "#,
                link.board_id,
                redeemer_id.as_uuid(),
                link_role.as_str(),
            )
            .execute(&mut *conn)
            .await?;

            increment_link_uses(&mut *conn, link.link_id).await?;
        }
        return Ok(None);
    }

    let owner_plan: PlanTier = link.owner_plan.parse()?;
    let limits = effective_plan(owner_plan, None).limits();
    let member_count = sqlx::query_scalar!(
        r#"
        SELECT COUNT(*) AS "count!"
        FROM board_members m
        INNER JOIN users u ON u.id = m.user_id
        WHERE m.board_id = $1 AND u.deleted_at IS NULL
        "#,
        link.board_id,
    )
    .fetch_one(&mut *conn)
    .await?;

    if !limits.allows_collaborator(member_count.cast_unsigned()) {
        return Ok(Some(RedeemShareLinkOutcome::CollaboratorLimitReached));
    }

    sqlx::query!(
        r#"
        INSERT INTO board_members (board_id, user_id, role, invited_by)
        VALUES ($1, $2, $3, $4)
        "#,
        link.board_id,
        redeemer_id.as_uuid(),
        link_role.as_str(),
        link.created_by,
    )
    .execute(&mut *conn)
    .await?;

    increment_link_uses(&mut *conn, link.link_id).await?;
    Ok(None)
}

async fn increment_link_uses(conn: &mut PgConnection, link_id: Uuid) -> Result<(), StoreError> {
    sqlx::query!(
        r#"
        UPDATE share_links
        SET uses = uses + 1
        WHERE id = $1
        "#,
        link_id,
    )
    .execute(conn)
    .await?;
    Ok(())
}
