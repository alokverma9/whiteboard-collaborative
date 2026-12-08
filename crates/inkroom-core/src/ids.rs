//! Strongly typed `UUIDv7` entity identifiers.

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};
use uuid::Uuid;

macro_rules! define_uuid_id {
    ($(#[$meta:meta])* $name:ident) => {
        $(#[$meta])*
        #[derive(
            Debug,
            Clone,
            Copy,
            PartialEq,
            Eq,
            Hash,
            PartialOrd,
            Ord,
            Serialize,
            Deserialize,
        )]
        #[serde(transparent)]
        pub struct $name(Uuid);

        impl $name {
            /// Generate a new time-ordered `UUIDv7` identifier.
            pub fn new_v7() -> Self {
                Self(Uuid::now_v7())
            }

            /// Wrap an existing [`Uuid`].
            pub const fn from_uuid(id: Uuid) -> Self {
                Self(id)
            }

            /// Return the inner [`Uuid`] value.
            pub const fn as_uuid(self) -> Uuid {
                self.0
            }
        }

        impl From<Uuid> for $name {
            fn from(value: Uuid) -> Self {
                Self(value)
            }
        }

        impl From<$name> for Uuid {
            fn from(value: $name) -> Self {
                value.0
            }
        }

        impl AsRef<Uuid> for $name {
            fn as_ref(&self) -> &Uuid {
                &self.0
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                self.0.fmt(f)
            }
        }

        impl FromStr for $name {
            type Err = uuid::Error;

            fn from_str(s: &str) -> Result<Self, Self::Err> {
                Uuid::parse_str(s).map(Self)
            }
        }
    };
}

define_uuid_id!(
    /// Unique identifier for a user (`users.id`).
    UserId
);

define_uuid_id!(
    /// Unique identifier for a whiteboard (`boards.id`).
    BoardId
);

define_uuid_id!(
    /// Unique identifier for a team workspace (`workspaces.id`).
    WorkspaceId
);

define_uuid_id!(
    /// Unique identifier for a board share link (`share_links.id`).
    ShareLinkId
);

define_uuid_id!(
    /// Unique identifier for a board version checkpoint (`board_versions.id`).
    VersionId
);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uuidv7_ids_have_version_7_and_roundtrip_string() {
        let user_id = UserId::new_v7();
        let board_id = BoardId::new_v7();
        let workspace_id = WorkspaceId::new_v7();

        assert_eq!(user_id.as_uuid().get_version_num(), 7);
        assert_eq!(board_id.as_uuid().get_version_num(), 7);
        assert_eq!(workspace_id.as_uuid().get_version_num(), 7);

        let parsed_user: UserId = user_id.to_string().parse().expect("valid uuid");
        let parsed_board: BoardId = board_id.to_string().parse().expect("valid uuid");
        assert_eq!(parsed_user, user_id);
        assert_eq!(parsed_board, board_id);
    }
}
