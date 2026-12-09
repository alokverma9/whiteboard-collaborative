//! Billing domain types (`SubjectType`, `PaidPlan`).

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::board::ParseEnumError;
use crate::plans::PlanTier;

/// Entity type that owns a Stripe billing account (`billing_accounts.subject_type`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SubjectType {
    /// Individual user account (`users.id`).
    User,
    /// Team workspace (`workspaces.id`).
    Workspace,
}

impl SubjectType {
    /// Canonical lowercase database/wire string representation.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::User => "user",
            Self::Workspace => "workspace",
        }
    }
}

impl fmt::Display for SubjectType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for SubjectType {
    type Err = ParseEnumError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "user" => Ok(Self::User),
            "workspace" => Ok(Self::Workspace),
            _ => Err(ParseEnumError {
                kind: "subject_type",
                value: s.to_owned(),
            }),
        }
    }
}

/// Paid subscription plans selectable via Stripe Checkout.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PaidPlan {
    /// Pro individual plan.
    Pro,
    /// Team workspace plan.
    Team,
}

impl PaidPlan {
    /// Convert to [`PlanTier`].
    pub const fn into_plan_tier(self) -> PlanTier {
        match self {
            Self::Pro => PlanTier::Pro,
            Self::Team => PlanTier::Team,
        }
    }

    /// Canonical lowercase string representation.
    pub const fn as_str(self) -> &'static str {
        self.into_plan_tier().as_str()
    }
}

/// Billing subject reference (`{ type, id }`) used in checkout/portal requests.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct BillingSubject {
    /// Subject kind (`user` or `workspace`).
    #[serde(rename = "type")]
    pub kind: SubjectType,
    /// Target `UserId` or `WorkspaceId`.
    pub id: Uuid,
}
