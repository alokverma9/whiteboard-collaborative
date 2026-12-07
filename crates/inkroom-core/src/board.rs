//! Board domain types (`Role`, `BoardVisibility`).

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};
use thiserror::Error;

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
    /// Canonical lowercase database/wire string representation.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Viewer => "viewer",
            Self::Editor => "editor",
            Self::Owner => "owner",
        }
    }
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
