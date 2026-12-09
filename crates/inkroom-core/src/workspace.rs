//! Team workspace domain types and validation.

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::board::{ParseEnumError, Role, TitleError, normalize_board_title};

/// Maximum length of a workspace slug in ASCII characters.
pub const MAX_WORKSPACE_SLUG_CHARS: usize = 64;

/// Member role within a team workspace (`workspace_members.role`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkspaceRole {
    /// Standard workspace member; inherits `editor` on workspace boards.
    Member,
    /// Workspace administrator; can manage members, billing, and audit logs.
    Admin,
}

impl WorkspaceRole {
    /// Canonical lowercase database/wire string representation.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Member => "member",
            Self::Admin => "admin",
        }
    }

    /// Returns `true` if this role has workspace administrator privileges.
    pub const fn is_admin(self) -> bool {
        matches!(self, Self::Admin)
    }

    /// Board role inherited by a workspace member on boards belonging to the workspace.
    pub const fn inherited_board_role(self) -> Role {
        match self {
            Self::Member => Role::Editor,
            Self::Admin => Role::Owner,
        }
    }
}

impl fmt::Display for WorkspaceRole {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for WorkspaceRole {
    type Err = ParseEnumError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "member" => Ok(Self::Member),
            "admin" => Ok(Self::Admin),
            _ => Err(ParseEnumError {
                kind: "workspace_role",
                value: s.to_owned(),
            }),
        }
    }
}

/// Validation failure returned by [`normalize_workspace_slug`].
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum SlugError {
    /// Slug is empty after trimming.
    #[error("slug must not be empty")]
    Empty,
    /// Slug exceeds [`MAX_WORKSPACE_SLUG_CHARS`] characters.
    #[error("slug must be at most {max} characters")]
    TooLong {
        /// Maximum allowed length.
        max: usize,
    },
    /// Slug contains invalid characters or leading/trailing/consecutive hyphens.
    #[error("slug must contain only lowercase ASCII letters, digits, and single hyphens")]
    InvalidFormat,
}

/// Normalize and validate a workspace name (same 1–120 NFC rules as board titles).
pub fn normalize_workspace_name(raw: &str) -> Result<String, TitleError> {
    normalize_board_title(raw)
}

/// Normalize and validate a workspace URL slug (`1..=64` lowercase `[a-z0-9-]`, no leading/trailing/consecutive `-`).
pub fn normalize_workspace_slug(raw: &str) -> Result<String, SlugError> {
    let trimmed = raw.trim().to_ascii_lowercase();
    if trimmed.is_empty() {
        return Err(SlugError::Empty);
    }
    if trimmed.len() > MAX_WORKSPACE_SLUG_CHARS {
        return Err(SlugError::TooLong {
            max: MAX_WORKSPACE_SLUG_CHARS,
        });
    }
    if trimmed.starts_with('-') || trimmed.ends_with('-') || trimmed.contains("--") {
        return Err(SlugError::InvalidFormat);
    }
    if !trimmed
        .bytes()
        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
    {
        return Err(SlugError::InvalidFormat);
    }
    Ok(trimmed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn workspace_role_inheritance() {
        assert_eq!(WorkspaceRole::Member.inherited_board_role(), Role::Editor);
        assert_eq!(WorkspaceRole::Admin.inherited_board_role(), Role::Owner);
        assert!(WorkspaceRole::Admin.is_admin());
        assert!(!WorkspaceRole::Member.is_admin());
    }

    #[test]
    fn slug_normalization_and_validation() {
        assert_eq!(
            normalize_workspace_slug("  Acme-Team-1 "),
            Ok("acme-team-1".to_owned())
        );
        assert_eq!(normalize_workspace_slug(""), Err(SlugError::Empty));
        assert_eq!(
            normalize_workspace_slug("-acme"),
            Err(SlugError::InvalidFormat)
        );
        assert_eq!(
            normalize_workspace_slug("acme-"),
            Err(SlugError::InvalidFormat)
        );
        assert_eq!(
            normalize_workspace_slug("acme--team"),
            Err(SlugError::InvalidFormat)
        );
        assert_eq!(
            normalize_workspace_slug("acme_team"),
            Err(SlugError::InvalidFormat)
        );
    }
}
