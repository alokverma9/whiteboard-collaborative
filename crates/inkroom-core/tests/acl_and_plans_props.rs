//! Exhaustive and property-based tests for ACLs and plan limits (`P04-02`).

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use inkroom_core::{
    board::{
        Action, MAX_BOARD_TITLE_CHARS, Role, TitleError, can, can_remove_member,
        normalize_board_title,
    },
    ids::UserId,
    plans::{ExportFormat, PlanTier, effective_plan},
};
use proptest::prelude::*;
use unicode_normalization::UnicodeNormalization;

fn arb_role() -> impl Strategy<Value = Role> {
    prop_oneof![Just(Role::Viewer), Just(Role::Editor), Just(Role::Owner)]
}

fn arb_action() -> impl Strategy<Value = Action> {
    prop_oneof![
        Just(Action::View),
        Just(Action::EditContent),
        Just(Action::SendPresence),
        Just(Action::UpdateMetadata),
        Just(Action::ManageMembers),
        Just(Action::DeleteBoard),
        Just(Action::Export),
        Just(Action::CreateVersion),
        Just(Action::RestoreVersion),
    ]
}

fn arb_plan() -> impl Strategy<Value = PlanTier> {
    prop_oneof![
        Just(PlanTier::Free),
        Just(PlanTier::Pro),
        Just(PlanTier::Team),
        Just(PlanTier::Enterprise),
    ]
}

#[test]
fn acl_matrix_exhaustive_matches_architecture_spec() {
    for role in Role::all() {
        for action in Action::all() {
            let expected = match (role, action) {
                (Role::Owner, _)
                | (
                    Role::Editor,
                    Action::View
                    | Action::EditContent
                    | Action::SendPresence
                    | Action::Export
                    | Action::CreateVersion,
                )
                | (Role::Viewer, Action::View | Action::SendPresence | Action::Export) => true,
                (Role::Editor | Role::Viewer, _) => false,
            };
            assert_eq!(
                can(role, action),
                expected,
                "ACL mismatch for role={role:?} action={action:?}"
            );
        }
    }
}

fn limit_ge(high: Option<u32>, low: Option<u32>) -> bool {
    match (high, low) {
        (None, _) => true,
        (Some(_), None) => false,
        (Some(h), Some(l)) => h >= l,
    }
}

proptest! {
    #[test]
    fn acl_privileges_are_monotonic_by_role(r1 in arb_role(), r2 in arb_role(), action in arb_action()) {
        prop_assume!(r1 <= r2);
        if can(r1, action) {
            prop_assert!(can(r2, action));
        }
        prop_assert_eq!(r2.is_at_least(r1), r2 >= r1);
    }

    #[test]
    fn remove_member_invariants(
        actor_role in arb_role(),
        target_role in arb_role(),
        same_user in any::<bool>(),
    ) {
        let actor_id = UserId::new_v7();
        let target_id = if same_user { actor_id } else { UserId::new_v7() };
        let allowed = can_remove_member(actor_role, actor_id, target_role, target_id);

        if target_role == Role::Owner {
            prop_assert!(!allowed, "owner can never be removed or self-leave");
        } else if same_user || actor_role == Role::Owner {
            prop_assert!(allowed);
        } else {
            prop_assert!(!allowed);
        }
    }

    #[test]
    fn effective_plan_prefers_workspace_when_present(
        owner_plan in arb_plan(),
        workspace_plan in proptest::option::of(arb_plan()),
    ) {
        let resolved = effective_plan(owner_plan, workspace_plan);
        if let Some(ws) = workspace_plan {
            prop_assert_eq!(resolved, ws);
        } else {
            prop_assert_eq!(resolved, owner_plan);
        }
    }

    #[test]
    fn plan_limits_are_monotonic_across_tiers(
        p_low in arb_plan(),
        p_high in arb_plan(),
        count in 0_u64..100_000,
    ) {
        prop_assume!(p_low.rank() <= p_high.rank());
        let low = p_low.limits();
        let high = p_high.limits();

        prop_assert!(limit_ge(high.max_boards, low.max_boards));
        prop_assert!(limit_ge(high.max_collaborators_per_board, low.max_collaborators_per_board));
        prop_assert!(limit_ge(high.max_objects_per_board, low.max_objects_per_board));
        prop_assert!(high.max_doc_bytes >= low.max_doc_bytes);

        for fmt in [ExportFormat::Png, ExportFormat::Svg, ExportFormat::Pdf] {
            if low.allows_export(fmt) {
                prop_assert!(high.allows_export(fmt));
            }
        }
        if low.workspaces_enabled {
            prop_assert!(high.workspaces_enabled);
        }
        if low.has_version_history() {
            prop_assert!(high.has_version_history());
        }

        if low.allows_board_creation(count) {
            prop_assert!(high.allows_board_creation(count));
        }
        if low.allows_collaborator(count) {
            prop_assert!(high.allows_collaborator(count));
        }
    }

    #[test]
    fn title_normalization_is_idempotent_and_enforces_bounds(raw in "\\PC{0,160}") {
        match normalize_board_title(&raw) {
            Ok(norm) => {
                prop_assert!(!norm.is_empty());
                prop_assert!(norm.chars().count() <= MAX_BOARD_TITLE_CHARS);
                prop_assert_eq!(norm.trim(), norm.as_str());
                prop_assert!(!norm.chars().any(char::is_control));
                prop_assert_eq!(norm.nfc().collect::<String>(), norm.clone());
                prop_assert_eq!(normalize_board_title(&norm), Ok(norm));
            }
            Err(TitleError::Empty) => {
                prop_assert!(raw.trim().is_empty());
            }
            Err(TitleError::ControlCharacters) => {
                prop_assert!(raw.trim().chars().any(char::is_control));
            }
            Err(TitleError::TooLong { max }) => {
                prop_assert_eq!(max, MAX_BOARD_TITLE_CHARS);
                let normalized: String = raw.nfc().collect();
                prop_assert!(normalized.trim().chars().count() > MAX_BOARD_TITLE_CHARS);
            }
        }
    }
}
