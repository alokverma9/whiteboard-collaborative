//! Integration tests for `inkroom-store` pools, repositories, constraints, cascades, and RLS (`P02-01`..`P02-06`).

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::time::Duration;

use inkroom_core::{
    board::{BoardVisibility, Role},
    ids::{BoardId, UserId},
    plans::PlanTier,
};
use inkroom_store::{
    BoardRepo, CreateBoard, MemberRepo, PgPool, PoolConfig, StoreError, UpsertUser, UserRepo,
    check_health, connect_pool,
};

async fn seed_user(pool: &PgPool, clerk_id: &str, name: &str) -> inkroom_store::User {
    UserRepo::upsert_by_clerk_id(
        pool,
        UpsertUser {
            clerk_user_id: clerk_id,
            display_name: name,
            avatar_url: Some("https://example.invalid/avatar.png"),
        },
    )
    .await
    .unwrap()
}

#[sqlx::test(migrator = "inkroom_store::MIGRATOR")]
async fn pool_enforces_statement_timeout_and_health_check_passes(pool: PgPool) {
    check_health(&pool, Duration::from_secs(2)).await.unwrap();

    // Build a dedicated pool with a very short statement_timeout using the same DB URL.
    let db_url = std::env::var("DATABASE_URL").expect("DATABASE_URL set by sqlx::test");
    let short_cfg = PoolConfig {
        max_connections: 2,
        min_connections: 1,
        statement_timeout: Duration::from_millis(50),
        ..PoolConfig::default()
    };
    let timed_pool = connect_pool(&db_url, &short_cfg).await.unwrap();

    let timeout_setting: String = sqlx::query_scalar("SHOW statement_timeout")
        .fetch_one(&timed_pool)
        .await
        .unwrap();
    assert_eq!(timeout_setting, "50ms");

    let sleep_res = sqlx::query_scalar::<_, i32>("SELECT 1 FROM pg_sleep(0.5)")
        .fetch_one(&timed_pool)
        .await;
    assert!(
        sleep_res.is_err(),
        "expected pg_sleep(0.5) to trip 50ms statement_timeout"
    );

    timed_pool.close().await;
}

#[sqlx::test(migrator = "inkroom_store::MIGRATOR")]
async fn user_repo_upserts_queries_updates_and_respects_soft_delete(pool: PgPool) {
    let created = UserRepo::upsert_by_clerk_id(
        &pool,
        UpsertUser {
            clerk_user_id: "clerk_user_alpha",
            display_name: "   ",
            avatar_url: None,
        },
    )
    .await
    .unwrap();

    assert_eq!(created.id.as_uuid().get_version_num(), 7);
    assert_eq!(created.display_name, "Anonymous");
    assert_eq!(created.plan, PlanTier::Free);

    let updated = UserRepo::upsert_by_clerk_id(
        &pool,
        UpsertUser {
            clerk_user_id: "clerk_user_alpha",
            display_name: "Alpha Tester",
            avatar_url: Some("https://example.invalid/a.png"),
        },
    )
    .await
    .unwrap();
    assert_eq!(updated.id, created.id);
    assert_eq!(updated.display_name, "Alpha Tester");
    assert_eq!(
        updated.avatar_url.as_deref(),
        Some("https://example.invalid/a.png")
    );

    let by_id = UserRepo::find_by_id(&pool, created.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(by_id.clerk_user_id, "clerk_user_alpha");

    let by_clerk = UserRepo::find_by_clerk_id(&pool, "clerk_user_alpha")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(by_clerk.id, created.id);

    let upgraded = UserRepo::update_plan(&pool, created.id, PlanTier::Team)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(upgraded.plan, PlanTier::Team);

    // Soft-deleted user is hidden from queries and cannot be resurrected via upsert.
    sqlx::query("UPDATE users SET deleted_at = now() WHERE id = $1")
        .bind(created.id.as_uuid())
        .execute(&pool)
        .await
        .unwrap();

    assert!(
        UserRepo::find_by_id(&pool, created.id)
            .await
            .unwrap()
            .is_none()
    );
    let resurrect = UserRepo::upsert_by_clerk_id(
        &pool,
        UpsertUser {
            clerk_user_id: "clerk_user_alpha",
            display_name: "Should Fail",
            avatar_url: None,
        },
    )
    .await;
    assert!(matches!(resurrect, Err(StoreError::NotFound)));
}

#[sqlx::test(migrator = "inkroom_store::MIGRATOR")]
async fn board_and_member_repos_crud_and_soft_delete(pool: PgPool) {
    let owner = seed_user(&pool, "clerk_owner_1", "Owner One").await;
    let editor = seed_user(&pool, "clerk_editor_2", "Editor Two").await;
    let outsider = seed_user(&pool, "clerk_outsider_3", "Outsider Three").await;

    let board = BoardRepo::create(
        &pool,
        CreateBoard {
            owner_id: owner.id,
            workspace_id: None,
            title: "System Diagram".to_owned(),
            visibility: BoardVisibility::Private,
        },
    )
    .await
    .unwrap();
    assert_eq!(board.id.as_uuid().get_version_num(), 7);
    assert_eq!(board.owner_id, owner.id);
    assert_eq!(board.visibility, BoardVisibility::Private);
    assert_eq!(
        UserRepo::count_owned_active_boards(&pool, owner.id)
            .await
            .unwrap(),
        1
    );

    assert_eq!(
        MemberRepo::find_role(&pool, board.id, owner.id)
            .await
            .unwrap(),
        Some(Role::Owner)
    );
    assert_eq!(
        MemberRepo::find_role(&pool, board.id, outsider.id)
            .await
            .unwrap(),
        None
    );

    MemberRepo::upsert(&pool, board.id, editor.id, Role::Editor, Some(owner.id))
        .await
        .unwrap();
    MemberRepo::upsert(&pool, board.id, editor.id, Role::Viewer, None)
        .await
        .unwrap();
    assert_eq!(
        MemberRepo::find_role(&pool, board.id, editor.id)
            .await
            .unwrap(),
        Some(Role::Viewer)
    );

    let members = MemberRepo::list_for_board(&pool, board.id).await.unwrap();
    assert_eq!(members.len(), 2);

    let fetched = BoardRepo::find_for_member(&pool, board.id, editor.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(fetched.role, Role::Viewer);

    let listed = BoardRepo::list_for_user(&pool, editor.id, 20)
        .await
        .unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].board.id, board.id);

    let patched = BoardRepo::update_metadata(
        &pool,
        board.id,
        Some("Updated Diagram"),
        Some(BoardVisibility::LinkView),
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(patched.title, "Updated Diagram");
    assert_eq!(patched.visibility, BoardVisibility::LinkView);

    // Owner cannot be removed via MemberRepo::remove, while non-owners can.
    assert!(!MemberRepo::remove(&pool, board.id, owner.id).await.unwrap());
    assert!(
        MemberRepo::remove(&pool, board.id, editor.id)
            .await
            .unwrap()
    );
    assert_eq!(
        MemberRepo::find_role(&pool, board.id, editor.id)
            .await
            .unwrap(),
        None
    );

    // Soft-delete hides the board from queries and decrements active board count.
    assert!(BoardRepo::soft_delete(&pool, board.id).await.unwrap());
    assert!(!BoardRepo::soft_delete(&pool, board.id).await.unwrap());
    assert!(
        BoardRepo::find_by_id(&pool, board.id)
            .await
            .unwrap()
            .is_none()
    );
    assert_eq!(
        UserRepo::count_owned_active_boards(&pool, owner.id)
            .await
            .unwrap(),
        0
    );
}

#[sqlx::test(migrator = "inkroom_store::MIGRATOR")]
async fn constraints_enforce_one_owner_per_board_and_check_rules(pool: PgPool) {
    let owner = seed_user(&pool, "clerk_owner_c", "Owner C").await;
    let second_user = seed_user(&pool, "clerk_second_c", "Second C").await;

    let board = BoardRepo::create(
        &pool,
        CreateBoard {
            owner_id: owner.id,
            workspace_id: None,
            title: "Constraint Board".to_owned(),
            visibility: BoardVisibility::Private,
        },
    )
    .await
    .unwrap();

    // Attempting to add a second owner violates `idx_board_members_one_owner`.
    let second_owner = MemberRepo::upsert(&pool, board.id, second_user.id, Role::Owner, None).await;
    let err = second_owner.unwrap_err();
    assert!(
        err.is_unique_violation(),
        "expected unique violation for second owner, got: {err}"
    );

    // Check constraints reject invalid plan, visibility, role, and title bounds directly in SQL.
    let bad_plan = sqlx::query(
        "INSERT INTO users (id, clerk_user_id, display_name, plan) VALUES ($1, $2, $3, $4)",
    )
    .bind(UserId::new_v7().as_uuid())
    .bind("clerk_bad_plan")
    .bind("Bad Plan")
    .bind("platinum")
    .execute(&pool)
    .await
    .unwrap_err();
    assert!(StoreError::from(bad_plan).is_check_violation());

    let bad_title =
        sqlx::query("INSERT INTO boards (id, owner_id, title, visibility) VALUES ($1, $2, $3, $4)")
            .bind(BoardId::new_v7().as_uuid())
            .bind(owner.id.as_uuid())
            .bind("x".repeat(121))
            .bind("private")
            .execute(&pool)
            .await
            .unwrap_err();
    assert!(StoreError::from(bad_title).is_check_violation());

    let bad_role =
        sqlx::query("INSERT INTO board_members (board_id, user_id, role) VALUES ($1, $2, $3)")
            .bind(board.id.as_uuid())
            .bind(second_user.id.as_uuid())
            .bind("admin")
            .execute(&pool)
            .await
            .unwrap_err();
    assert!(StoreError::from(bad_role).is_check_violation());
}

#[sqlx::test(migrator = "inkroom_store::MIGRATOR")]
async fn cascade_rules_delete_children_with_board_and_protect_owner_fk(pool: PgPool) {
    let owner = seed_user(&pool, "clerk_owner_del", "Owner Del").await;
    let member = seed_user(&pool, "clerk_member_del", "Member Del").await;
    let inviter = seed_user(&pool, "clerk_inviter_del", "Inviter Del").await;

    let board = BoardRepo::create(
        &pool,
        CreateBoard {
            owner_id: owner.id,
            workspace_id: None,
            title: "Cascade Board".to_owned(),
            visibility: BoardVisibility::Private,
        },
    )
    .await
    .unwrap();

    MemberRepo::upsert(&pool, board.id, member.id, Role::Editor, Some(inviter.id))
        .await
        .unwrap();

    sqlx::query("INSERT INTO board_updates (board_id, data) VALUES ($1, $2)")
        .bind(board.id.as_uuid())
        .bind(vec![1_u8, 2, 3, 4])
        .execute(&pool)
        .await
        .unwrap();

    // Deleting an inviter sets `invited_by` to NULL without deleting the member row.
    sqlx::query("DELETE FROM users WHERE id = $1")
        .bind(inviter.id.as_uuid())
        .execute(&pool)
        .await
        .unwrap();
    let invited_by: Option<uuid::Uuid> = sqlx::query_scalar(
        "SELECT invited_by FROM board_members WHERE board_id = $1 AND user_id = $2",
    )
    .bind(board.id.as_uuid())
    .bind(member.id.as_uuid())
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(invited_by, None);

    // Deleting a user who still owns a board is blocked by `boards.owner_id` FK (no cascade).
    let delete_owner_err = sqlx::query("DELETE FROM users WHERE id = $1")
        .bind(owner.id.as_uuid())
        .execute(&pool)
        .await
        .unwrap_err();
    assert!(StoreError::from(delete_owner_err).is_foreign_key_violation());

    // Hard-deleting a board cascades to `board_members` and `board_updates`.
    sqlx::query("DELETE FROM boards WHERE id = $1")
        .bind(board.id.as_uuid())
        .execute(&pool)
        .await
        .unwrap();

    let member_count: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM board_members WHERE board_id = $1")
            .bind(board.id.as_uuid())
            .fetch_one(&pool)
            .await
            .unwrap();
    let update_count: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM board_updates WHERE board_id = $1")
            .bind(board.id.as_uuid())
            .fetch_one(&pool)
            .await
            .unwrap();

    assert_eq!(member_count, 0);
    assert_eq!(update_count, 0);
}

#[sqlx::test(migrator = "inkroom_store::MIGRATOR")]
async fn rls_is_enabled_with_deny_all_on_every_application_table(pool: PgPool) {
    let tables: Vec<(String, bool)> = sqlx::query_as(
        r"
        SELECT tablename, rowsecurity
        FROM pg_tables
        WHERE schemaname = 'public' AND tablename <> '_sqlx_migrations'
        ORDER BY tablename
        ",
    )
    .fetch_all(&pool)
    .await
    .unwrap();

    let table_names: Vec<&str> = tables.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(
        table_names,
        vec!["board_members", "board_updates", "boards", "users"]
    );

    for (table, rls_enabled) in &tables {
        assert!(
            *rls_enabled,
            "table '{table}' in schema public must have ROW LEVEL SECURITY enabled"
        );
    }

    // No permissive RLS policies should exist (deny-all for non-owner roles).
    let policy_count: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM pg_policies WHERE schemaname = 'public'")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(policy_count, 0, "expected deny-all RLS with zero policies");

    // PUBLIC must hold no table privileges on application tables.
    for table in &table_names {
        let public_select: bool =
            sqlx::query_scalar("SELECT has_table_privilege('public', $1, 'SELECT')")
                .bind(*table)
                .fetch_one(&pool)
                .await
                .unwrap();
        assert!(
            !public_select,
            "PUBLIC role must not have SELECT privilege on {table}"
        );
    }
}
