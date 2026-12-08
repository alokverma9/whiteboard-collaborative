//! Board domain types (`Role`, `Action`, `can`, `BoardVisibility`, title normalization).

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};
use thiserror::Error;
use unicode_normalization::UnicodeNormalization;

use crate::ids::UserId;

/// Maximum length of a board title in Unicode scalar values (matches DB `char_length` check).
pub const MAX_BOARD_TITLE_CHARS: usize = 120;

/// Maximum length of a version label in Unicode scalar values (matches DB `char_length` check).
pub const MAX_VERSION_LABEL_CHARS: usize = 120;

/// Error returned when parsing a domain enum from a string fails.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("invalid {kind} value: {value}")]
pub struct ParseEnumError {
    /// Name of the domain type being parsed.
    pub kind: &'static str,
    /// Invalid raw value.
    pub value: String,
}

/// Collaborator role on a board (`board_members.role`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    /// Read-only participant.
    Viewer,
    /// Can edit board contents and create manual versions.
    Editor,
    /// Board owner with full administrative and deletion control.
    Owner,
}

impl Role {
    /// All collaborator roles ordered from least to greatest privilege.
    pub const fn all() -> [Self; 3] {
        [Self::Viewer, Self::Editor, Self::Owner]
    }

    /// Canonical lowercase database/wire string representation.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Viewer => "viewer",
            Self::Editor => "editor",
            Self::Owner => "owner",
        }
    }

    const fn rank(self) -> u8 {
        match self {
            Self::Viewer => 0,
            Self::Editor => 1,
            Self::Owner => 2,
        }
    }

    /// Returns `true` if `self` has at least the privileges of `required`.
    pub const fn is_at_least(self, required: Self) -> bool {
        self.rank() >= required.rank()
    }
}

/// Non-owner collaborator role assignable via membership API or share links.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CollaboratorRole {
    /// Read-only participant.
    Viewer,
    /// Can edit board contents and create manual versions.
    Editor,
}

impl CollaboratorRole {
    /// Convert to the unified board [`Role`].
    pub const fn into_role(self) -> Role {
        match self {
            Self::Viewer => Role::Viewer,
            Self::Editor => Role::Editor,
        }
    }

    /// Canonical lowercase database/wire string representation.
    pub const fn as_str(self) -> &'static str {
        self.into_role().as_str()
    }
}

impl From<CollaboratorRole> for Role {
    fn from(value: CollaboratorRole) -> Self {
        value.into_role()
    }
}

/// Board authorization action checked by [`can`] (`docs/ARCHITECTURE.md` §6).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    /// View board metadata, members, and receive live updates/presence.
    View,
    /// Send CRDT document updates.
    EditContent,
    /// Send ephemeral presence and cursor updates.
    SendPresence,
    /// Rename the board or change its visibility.
    UpdateMetadata,
    /// Manage board members and share links.
    ManageMembers,
    /// Soft-delete the board.
    DeleteBoard,
    /// Export the board (format entitlement checked separately via [`crate::plans`]).
    Export,
    /// Create a named version checkpoint (plan entitlement checked separately).
    CreateVersion,
    /// Restore a previous version (plan entitlement checked separately).
    RestoreVersion,
}

impl Action {
    /// All board actions defined in the authorization matrix.
    pub const fn all() -> [Self; 9] {
        [
            Self::View,
            Self::EditContent,
            Self::SendPresence,
            Self::UpdateMetadata,
            Self::ManageMembers,
            Self::DeleteBoard,
            Self::Export,
            Self::CreateVersion,
            Self::RestoreVersion,
        ]
    }
}

/// Pure server-side ACL matrix (`docs/ARCHITECTURE.md` §6).
pub const fn can(role: Role, action: Action) -> bool {
    match role {
        Role::Owner => true,
        Role::Editor => matches!(
            action,
            Action::View
                | Action::EditContent
                | Action::SendPresence
                | Action::Export
                | Action::CreateVersion
        ),
        Role::Viewer => matches!(action, Action::View | Action::SendPresence | Action::Export),
    }
}

/// Returns `true` if `actor` may remove `target` from a board's membership list.
///
/// The board owner can never be removed or self-leave (boards always keep exactly one owner).
/// Any non-owner member may remove themselves (self-leave), and an owner may remove any non-owner.
pub fn can_remove_member(
    actor_role: Role,
    actor_id: UserId,
    target_role: Role,
    target_id: UserId,
) -> bool {
    if matches!(target_role, Role::Owner) {
        return false;
    }
    can(actor_role, Action::ManageMembers) || actor_id == target_id
}

/// Validation failure returned by [`normalize_board_title`].
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum TitleError {
    /// Title is empty after trimming whitespace.
    #[error("title must not be empty")]
    Empty,
    /// Title exceeds [`MAX_BOARD_TITLE_CHARS`] characters.
    #[error("title must be at most {max} characters")]
    TooLong {
        /// Maximum allowed character count.
        max: usize,
    },
    /// Title contains disallowed control characters.
    #[error("title must not contain control characters")]
    ControlCharacters,
}

/// Normalize a user-supplied label (title or version name) using Unicode NFC, trim whitespace,
/// reject control characters, and enforce `1..=max_chars` bounds (`S-13`).
fn normalize_label(raw: &str, max_chars: usize) -> Result<String, TitleError> {
    let normalized: String = raw.nfc().collect();
    let trimmed = normalized.trim();
    if trimmed.is_empty() {
        return Err(TitleError::Empty);
    }
    if trimmed.chars().any(char::is_control) {
        return Err(TitleError::ControlCharacters);
    }
    if trimmed.chars().count() > max_chars {
        return Err(TitleError::TooLong { max: max_chars });
    }
    Ok(trimmed.to_owned())
}

/// Normalize a user-supplied board title using Unicode NFC, trim whitespace,
/// reject control characters, and enforce `1..=120` character bounds (`S-13`).
pub fn normalize_board_title(raw: &str) -> Result<String, TitleError> {
    normalize_label(raw, MAX_BOARD_TITLE_CHARS)
}

/// Normalize a user-supplied version label using Unicode NFC, trim whitespace,
/// reject control characters, and enforce `1..=120` character bounds (`S-13`).
pub fn normalize_version_label(raw: &str) -> Result<String, TitleError> {
    normalize_label(raw, MAX_VERSION_LABEL_CHARS)
}

impl fmt::Display for Role {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for Role {
    type Err = ParseEnumError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "viewer" => Ok(Self::Viewer),
            "editor" => Ok(Self::Editor),
            "owner" => Ok(Self::Owner),
            _ => Err(ParseEnumError {
                kind: "role",
                value: s.to_owned(),
            }),
        }
    }
}

impl TryFrom<&str> for Role {
    type Error = ParseEnumError;

    fn try_from(value: &str) -> Result<Self, Self::Error> {
        value.parse()
    }
}

/// Board sharing visibility mode (`boards.visibility`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BoardVisibility {
    /// Only explicit members may access the board.
    #[default]
    Private,
    /// Anyone with a view link may view.
    LinkView,
    /// Anyone with an edit link may edit.
    LinkEdit,
}

impl BoardVisibility {
    /// Canonical lowercase database/wire string representation.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Private => "private",
            Self::LinkView => "link_view",
            Self::LinkEdit => "link_edit",
        }
    }
}

impl fmt::Display for BoardVisibility {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for BoardVisibility {
    type Err = ParseEnumError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "private" => Ok(Self::Private),
            "link_view" => Ok(Self::LinkView),
            "link_edit" => Ok(Self::LinkEdit),
            _ => Err(ParseEnumError {
                kind: "board_visibility",
                value: s.to_owned(),
            }),
        }
    }
}

impl TryFrom<&str> for BoardVisibility {
    type Error = ParseEnumError;

    fn try_from(value: &str) -> Result<Self, Self::Error> {
        value.parse()
    }
}

/// Kind of persisted board version checkpoint (`board_versions.kind`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VersionKind {
    /// Periodic automatic checkpoint during active editing or on last disconnect.
    Auto,
    /// User-initiated named version checkpoint.
    Manual,
    /// Automatic checkpoint taken immediately before a version restore.
    PreRestore,
}

impl VersionKind {
    /// Canonical lowercase database/wire string representation.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Manual => "manual",
            Self::PreRestore => "pre_restore",
        }
    }
}

impl fmt::Display for VersionKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for VersionKind {
    type Err = ParseEnumError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "auto" => Ok(Self::Auto),
            "manual" => Ok(Self::Manual),
            "pre_restore" => Ok(Self::PreRestore),
            _ => Err(ParseEnumError {
                kind: "version_kind",
                value: s.to_owned(),
            }),
        }
    }
}

impl TryFrom<&str> for VersionKind {
    type Error = ParseEnumError;

    fn try_from(value: &str) -> Result<Self, Self::Error> {
        value.parse()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn role_and_visibility_roundtrip() {
        for role in [Role::Viewer, Role::Editor, Role::Owner] {
            let parsed: Role = role.as_str().parse().expect("valid role");
            assert_eq!(parsed, role);
        }
        for vis in [
            BoardVisibility::Private,
            BoardVisibility::LinkView,
            BoardVisibility::LinkEdit,
        ] {
            let parsed: BoardVisibility = vis.as_str().parse().expect("valid visibility");
            assert_eq!(parsed, vis);
        }
        assert!("admin".parse::<Role>().is_err());
        assert!("public".parse::<BoardVisibility>().is_err());
    }
}
