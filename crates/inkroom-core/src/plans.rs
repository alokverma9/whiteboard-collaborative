//! Plan tiers and resource limits (single source of truth).
//!
//! See `docs/PRD.md` §5 and `docs/ARCHITECTURE.md` §8 for authoritative defaults.

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

use crate::board::ParseEnumError;

/// Supported export formats.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ExportFormat {
    /// Portable Network Graphics raster export.
    Png,
    /// Scalable Vector Graphics vector export.
    Svg,
    /// Portable Document Format export (Pro and above).
    Pdf,
}

/// Subscription / deployment plan tier.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlanTier {
    /// Free tier for trying Inkroom.
    Free,
    /// Pro tier for individuals and small groups.
    Pro,
    /// Team tier with workspaces, audit log, and version history.
    Team,
    /// Self-hosted Enterprise tier with configurable limits.
    Enterprise,
}

/// Resource limits and entitlements for a [`PlanTier`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlanLimits {
    /// Plan tier identifier.
    pub tier: PlanTier,
    /// Maximum owned boards (`None` means unlimited).
    pub max_boards: Option<u32>,
    /// Maximum collaborators per board including the owner (`None` means configurable/unlimited).
    pub max_collaborators_per_board: Option<u32>,
    /// Maximum objects per board (`None` means configurable/unlimited).
    pub max_objects_per_board: Option<u32>,
    /// Maximum encoded CRDT document size in bytes.
    pub max_doc_bytes: usize,
    /// Export formats permitted on this plan.
    pub export_formats: Vec<ExportFormat>,
    /// Retention window in days for version history (`None` if disabled or configurable).
    pub version_history_days: Option<u32>,
    /// Whether workspaces, admin roles, and audit log are enabled.
    pub workspaces_enabled: bool,
    /// Whether limits are operator-configurable (Enterprise self-host).
    pub configurable: bool,
}

impl PlanTier {
    /// Returns all plan tiers in display order.
    pub const fn all() -> [Self; 4] {
        [Self::Free, Self::Pro, Self::Team, Self::Enterprise]
    }

    /// Canonical lowercase database/wire string representation.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Free => "free",
            Self::Pro => "pro",
            Self::Team => "team",
            Self::Enterprise => "enterprise",
        }
    }

    /// Returns the canonical static limits for this plan tier.
    pub fn limits(self) -> PlanLimits {
        match self {
            Self::Free => PlanLimits {
                tier: Self::Free,
                max_boards: Some(3),
                max_collaborators_per_board: Some(3),
                max_objects_per_board: Some(2_000),
                max_doc_bytes: 2 * 1024 * 1024,
                export_formats: vec![ExportFormat::Png, ExportFormat::Svg],
                version_history_days: None,
                workspaces_enabled: false,
                configurable: false,
            },
            Self::Pro => PlanLimits {
                tier: Self::Pro,
                max_boards: None,
                max_collaborators_per_board: Some(25),
                max_objects_per_board: Some(20_000),
                max_doc_bytes: 16 * 1024 * 1024,
                export_formats: vec![ExportFormat::Png, ExportFormat::Svg, ExportFormat::Pdf],
                version_history_days: None,
                workspaces_enabled: false,
                configurable: false,
            },
            Self::Team => PlanLimits {
                tier: Self::Team,
                max_boards: None,
                max_collaborators_per_board: Some(50),
                max_objects_per_board: Some(50_000),
                max_doc_bytes: 32 * 1024 * 1024,
                export_formats: vec![ExportFormat::Png, ExportFormat::Svg, ExportFormat::Pdf],
                version_history_days: Some(30),
                workspaces_enabled: true,
                configurable: false,
            },
            Self::Enterprise => PlanLimits {
                tier: Self::Enterprise,
                max_boards: None,
                max_collaborators_per_board: None,
                max_objects_per_board: None,
                max_doc_bytes: 32 * 1024 * 1024,
                export_formats: vec![ExportFormat::Png, ExportFormat::Svg, ExportFormat::Pdf],
                version_history_days: None,
                workspaces_enabled: true,
                configurable: true,
            },
        }
    }
}

impl fmt::Display for PlanTier {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for PlanTier {
    type Err = ParseEnumError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "free" => Ok(Self::Free),
            "pro" => Ok(Self::Pro),
            "team" => Ok(Self::Team),
            "enterprise" => Ok(Self::Enterprise),
            _ => Err(ParseEnumError {
                kind: "plan_tier",
                value: s.to_owned(),
            }),
        }
    }
}

impl TryFrom<&str> for PlanTier {
    type Error = ParseEnumError;

    fn try_from(value: &str) -> Result<Self, Self::Error> {
        value.parse()
    }
}

/// Returns all plan limit definitions in display order.
pub fn all_plans() -> Vec<PlanLimits> {
    PlanTier::all().into_iter().map(PlanTier::limits).collect()
}

/// Resolve the effective plan for a board (`docs/DATABASE_SCHEMA.md`:
/// `workspace.plan` when `board.workspace_id` is present, otherwise `owner.plan`).
pub const fn effective_plan(owner_plan: PlanTier, workspace_plan: Option<PlanTier>) -> PlanTier {
    match workspace_plan {
        Some(plan) => plan,
        None => owner_plan,
    }
}

impl PlanTier {
    /// Numeric ordering of plan tiers from lowest (`Free`) to highest (`Enterprise`).
    pub const fn rank(self) -> u8 {
        match self {
            Self::Free => 0,
            Self::Pro => 1,
            Self::Team => 2,
            Self::Enterprise => 3,
        }
    }
}

impl PlanLimits {
    /// Returns `true` if `current_owned_boards` is strictly below `max_boards` (or unlimited).
    pub fn allows_board_creation(&self, current_owned_boards: u64) -> bool {
        self.max_boards
            .is_none_or(|max| current_owned_boards < u64::from(max))
    }

    /// Returns `true` if `current_collaborators` is strictly below `max_collaborators_per_board` (or unlimited).
    pub fn allows_collaborator(&self, current_collaborators: u64) -> bool {
        self.max_collaborators_per_board
            .is_none_or(|max| current_collaborators < u64::from(max))
    }

    /// Returns `true` if `format` is enabled for this plan.
    pub fn allows_export(&self, format: ExportFormat) -> bool {
        self.export_formats.contains(&format)
    }

    /// Returns `true` if version history is enabled on this plan (fixed retention or configurable).
    pub const fn has_version_history(&self) -> bool {
        self.version_history_days.is_some() || self.configurable
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn free_plan_matches_prd_limits() {
        let free = PlanTier::Free.limits();
        assert_eq!(free.max_boards, Some(3));
        assert_eq!(free.max_collaborators_per_board, Some(3));
        assert_eq!(free.max_objects_per_board, Some(2_000));
        assert_eq!(free.max_doc_bytes, 2 * 1024 * 1024);
        assert!(!free.export_formats.contains(&ExportFormat::Pdf));
        assert!(!free.workspaces_enabled);
    }

    #[test]
    fn all_plans_returns_four_tiers_in_order() {
        let plans = all_plans();
        let tiers: Vec<PlanTier> = plans.into_iter().map(|p| p.tier).collect();
        assert_eq!(
            tiers,
            vec![
                PlanTier::Free,
                PlanTier::Pro,
                PlanTier::Team,
                PlanTier::Enterprise
            ]
        );
    }
}
