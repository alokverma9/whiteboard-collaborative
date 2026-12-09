//! Billing accounts and Stripe webhook idempotency repository (`billing_accounts`, `webhook_events`).

use inkroom_core::{billing::SubjectType, plans::PlanTier};
use sqlx::{PgExecutor, PgPool};
use time::OffsetDateTime;
use uuid::Uuid;

use crate::error::StoreError;

/// Domain billing account mapped from `billing_accounts`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BillingAccount {
    /// Internal `UUIDv7` primary key.
    pub id: Uuid,
    /// Subject kind (`user` or `workspace`).
    pub subject_type: SubjectType,
    /// Subject ID (`users.id` or `workspaces.id`).
    pub subject_id: Uuid,
    /// Stripe customer ID (`cus_...`).
    pub stripe_customer_id: String,
    /// Active Stripe subscription ID (`sub_...`), if any.
    pub stripe_subscription_id: Option<String>,
    /// Subscription status (`active`, `trialing`, `past_due`, `canceled`, etc.).
    pub status: String,
    /// Current effective plan tier.
    pub plan: PlanTier,
    /// End of the current billing period.
    pub current_period_end: Option<OffsetDateTime>,
    /// Last update timestamp (UTC).
    pub updated_at: OffsetDateTime,
}

struct RawBillingAccountRow {
    id: Uuid,
    subject_type: String,
    subject_id: Uuid,
    stripe_customer_id: String,
    stripe_subscription_id: Option<String>,
    status: String,
    plan: String,
    current_period_end: Option<OffsetDateTime>,
    updated_at: OffsetDateTime,
}

impl TryFrom<RawBillingAccountRow> for BillingAccount {
    type Error = StoreError;

    fn try_from(row: RawBillingAccountRow) -> Result<Self, Self::Error> {
        Ok(Self {
            id: row.id,
            subject_type: row.subject_type.parse()?,
            subject_id: row.subject_id,
            stripe_customer_id: row.stripe_customer_id,
            stripe_subscription_id: row.stripe_subscription_id,
            status: row.status,
            plan: row.plan.parse()?,
            current_period_end: row.current_period_end,
            updated_at: row.updated_at,
        })
    }
}

/// Explicit queries for `billing_accounts` and `webhook_events`.
pub struct BillingRepo;

impl BillingRepo {
    /// Look up a billing account by subject (`user` or `workspace`).
    pub async fn find_by_subject<'e, E>(
        executor: E,
        subject_type: SubjectType,
        subject_id: Uuid,
    ) -> Result<Option<BillingAccount>, StoreError>
    where
        E: PgExecutor<'e>,
    {
        let row = sqlx::query_as!(
            RawBillingAccountRow,
            r#"
            SELECT
                id, subject_type, subject_id, stripe_customer_id,
                stripe_subscription_id, status, plan, current_period_end, updated_at
            FROM billing_accounts
            WHERE subject_type = $1 AND subject_id = $2
            "#,
            subject_type.as_str(),
            subject_id,
        )
        .fetch_optional(executor)
        .await?;

        row.map(BillingAccount::try_from).transpose()
    }

    /// Look up a billing account by Stripe customer ID.
    pub async fn find_by_customer_id<'e, E>(
        executor: E,
        stripe_customer_id: &str,
    ) -> Result<Option<BillingAccount>, StoreError>
    where
        E: PgExecutor<'e>,
    {
        let row = sqlx::query_as!(
            RawBillingAccountRow,
            r#"
            SELECT
                id, subject_type, subject_id, stripe_customer_id,
                stripe_subscription_id, status, plan, current_period_end, updated_at
            FROM billing_accounts
            WHERE stripe_customer_id = $1
            "#,
            stripe_customer_id,
        )
        .fetch_optional(executor)
        .await?;

        row.map(BillingAccount::try_from).transpose()
    }

    /// Create or return the billing account for `(subject_type, subject_id)`.
    pub async fn upsert_customer<'e, E>(
        executor: E,
        subject_type: SubjectType,
        subject_id: Uuid,
        stripe_customer_id: &str,
    ) -> Result<BillingAccount, StoreError>
    where
        E: PgExecutor<'e>,
    {
        let id = Uuid::now_v7();
        let row = sqlx::query_as!(
            RawBillingAccountRow,
            r#"
            INSERT INTO billing_accounts (id, subject_type, subject_id, stripe_customer_id)
            VALUES ($1, $2, $3, $4)
            ON CONFLICT (subject_type, subject_id)
            DO UPDATE SET
                stripe_customer_id = EXCLUDED.stripe_customer_id,
                updated_at = now()
            RETURNING
                id, subject_type, subject_id, stripe_customer_id,
                stripe_subscription_id, status, plan, current_period_end, updated_at
            "#,
            id,
            subject_type.as_str(),
            subject_id,
            stripe_customer_id,
        )
        .fetch_one(executor)
        .await?;

        BillingAccount::try_from(row)
    }

    /// Record a Stripe webhook event ID for idempotency.
    ///
    /// Returns `true` if this event has not been seen before, or `false` if it is a duplicate.
    pub async fn record_webhook_event_if_new<'e, E>(
        executor: E,
        event_id: &str,
        event_type: &str,
    ) -> Result<bool, StoreError>
    where
        E: PgExecutor<'e>,
    {
        let inserted = sqlx::query_scalar!(
            r#"
            INSERT INTO webhook_events (id, type)
            VALUES ($1, $2)
            ON CONFLICT (id) DO NOTHING
            RETURNING id
            "#,
            event_id,
            event_type,
        )
        .fetch_optional(executor)
        .await?;

        Ok(inserted.is_some())
    }

    /// Atomically update `billing_accounts` and the corresponding `users.plan` or `workspaces.plan`.
    ///
    /// Returns the updated [`BillingAccount`] if a matching `stripe_customer_id` exists.
    pub async fn apply_subscription_state(
        pool: &PgPool,
        stripe_customer_id: &str,
        stripe_subscription_id: Option<&str>,
        status: &str,
        plan: PlanTier,
        current_period_end: Option<OffsetDateTime>,
    ) -> Result<Option<BillingAccount>, StoreError> {
        let mut tx = pool.begin().await?;

        let row = sqlx::query_as!(
            RawBillingAccountRow,
            r#"
            UPDATE billing_accounts
            SET
                stripe_subscription_id = $2,
                status = $3,
                plan = $4,
                current_period_end = $5,
                updated_at = now()
            WHERE stripe_customer_id = $1
            RETURNING
                id, subject_type, subject_id, stripe_customer_id,
                stripe_subscription_id, status, plan, current_period_end, updated_at
            "#,
            stripe_customer_id,
            stripe_subscription_id,
            status,
            plan.as_str(),
            current_period_end,
        )
        .fetch_optional(&mut *tx)
        .await?;

        let Some(row) = row else {
            tx.rollback().await?;
            return Ok(None);
        };

        let account = BillingAccount::try_from(row)?;

        match account.subject_type {
            SubjectType::User => {
                sqlx::query!(
                    r#"
                    UPDATE users
                    SET plan = $2, updated_at = now()
                    WHERE id = $1
                    "#,
                    account.subject_id,
                    plan.as_str(),
                )
                .execute(&mut *tx)
                .await?;
            }
            SubjectType::Workspace => {
                sqlx::query!(
                    r#"
                    UPDATE workspaces
                    SET plan = $2, updated_at = now()
                    WHERE id = $1
                    "#,
                    account.subject_id,
                    plan.as_str(),
                )
                .execute(&mut *tx)
                .await?;
            }
        }

        tx.commit().await?;
        Ok(Some(account))
    }
}
