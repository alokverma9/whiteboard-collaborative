//! Integration tests for `inkroom-store` pools, repositories, constraints, cascades, and RLS (`P02-01`..`P02-06`).

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::time::Duration;

use inkroom_core::{
    board::{BoardVisibility, CollaboratorRole, Role, VersionKind},
    ids::{BoardId, UserId, VersionId},
    plans::PlanTier,
};
use inkroom_store::{
    BlobStore, BoardCursor, BoardRepo, BoardScope, BoardUpdatesRepo, BoardVersionRepo, CreateBoard,
    CreateBoardVersion, CreateShareLink, MemberRepo, PgPool, PoolConfig, RedeemShareLinkOutcome,
    RemoveMemberOutcome, ShareLinkRepo, StoreError, UpsertUser, UserRepo, check_health,
    connect_pool, snapshot_key, version_key,
};
use time::{Duration as TimeDuration, OffsetDateTime};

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
        vec![
            "audit_log",
            "billing_accounts",
            "board_members",
            "board_updates",
            "board_versions",
            "boards",
            "share_links",
            "users",
            "webhook_events",
            "workspace_members",
            "workspaces",
        ]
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

#[sqlx::test(migrator = "inkroom_store::MIGRATOR")]
async fn board_pagination_scope_and_share_link_repo_behave_correctly(pool: PgPool) {
    let alice = seed_user(&pool, "clerk_alice_p04", "Alice").await;
    let bob = seed_user(&pool, "clerk_bob_p04", "Bob").await;
    let carol = seed_user(&pool, "clerk_carol_p04", "Carol").await;
    let dave = seed_user(&pool, "clerk_dave_p04", "Dave").await;

    // Free plan allows 3 owned boards.
    let b1 = BoardRepo::create_enforcing_limit(
        &pool,
        CreateBoard {
            owner_id: alice.id,
            workspace_id: None,
            title: "  Board \u{0065}\u{0301} 1  ".to_owned(),
            visibility: BoardVisibility::Private,
        },
    )
    .await
    .unwrap();
    assert_eq!(b1.title, "Board \u{00e9} 1");

    let b2 = BoardRepo::create_enforcing_limit(
        &pool,
        CreateBoard {
            owner_id: alice.id,
            workspace_id: None,
            title: "Board 2".to_owned(),
            visibility: BoardVisibility::Private,
        },
    )
    .await
    .unwrap();

    let b3 = BoardRepo::create_enforcing_limit(
        &pool,
        CreateBoard {
            owner_id: alice.id,
            workspace_id: None,
            title: "Board 3".to_owned(),
            visibility: BoardVisibility::Private,
        },
    )
    .await
    .unwrap();

    let over_limit = BoardRepo::create_enforcing_limit(
        &pool,
        CreateBoard {
            owner_id: alice.id,
            workspace_id: None,
            title: "Board 4".to_owned(),
            visibility: BoardVisibility::Private,
        },
    )
    .await
    .unwrap_err();
    assert!(matches!(over_limit, StoreError::PlanLimitReached));

    // Bob creates a board and adds Alice as viewer -> appears in Alice's `shared` scope.
    let bob_board = BoardRepo::create_enforcing_limit(
        &pool,
        CreateBoard {
            owner_id: bob.id,
            workspace_id: None,
            title: "Bob Board".to_owned(),
            visibility: BoardVisibility::Private,
        },
    )
    .await
    .unwrap();
    MemberRepo::upsert_within_limit(
        &pool,
        bob_board.id,
        alice.id,
        CollaboratorRole::Viewer,
        Some(bob.id),
        &PlanTier::Free.limits(),
    )
    .await
    .unwrap();

    // Paginate Alice's owned boards 2 at a time.
    let page1 = BoardRepo::list_for_user_paginated(&pool, alice.id, BoardScope::Owned, 2, None)
        .await
        .unwrap();
    assert_eq!(page1.items.len(), 2);
    assert!(page1.next_cursor.is_some());
    let cursor = BoardCursor::decode(page1.next_cursor.as_deref().unwrap()).unwrap();
    let page2 =
        BoardRepo::list_for_user_paginated(&pool, alice.id, BoardScope::Owned, 2, Some(cursor))
            .await
            .unwrap();
    assert_eq!(page2.items.len(), 1);
    assert!(page2.next_cursor.is_none());

    let mut owned_ids: Vec<BoardId> = page1
        .items
        .iter()
        .chain(page2.items.iter())
        .map(|b| b.board.id)
        .collect();
    owned_ids.sort();
    let mut expected_ids = vec![b1.id, b2.id, b3.id];
    expected_ids.sort();
    assert_eq!(owned_ids, expected_ids);

    // Shared scope for Alice returns only Bob's board.
    let shared = BoardRepo::list_for_user_paginated(&pool, alice.id, BoardScope::Shared, 10, None)
        .await
        .unwrap();
    assert_eq!(shared.items.len(), 1);
    assert_eq!(shared.items[0].board.id, bob_board.id);

    // Share link on b1 with max_uses = 2.
    let hash_active = [0x11_u8; 32];
    let link = ShareLinkRepo::create(
        &pool,
        CreateShareLink {
            board_id: b1.id,
            token_hash: hash_active,
            role: CollaboratorRole::Editor,
            expires_at: Some(OffsetDateTime::now_utc() + TimeDuration::hours(1)),
            max_uses: Some(2),
            created_by: alice.id,
        },
    )
    .await
    .unwrap();
    assert_eq!(link.uses, 0);

    // Bob and Carol redeem (brings b1 to 3 members: Alice owner + Bob + Carol).
    let r1 = ShareLinkRepo::redeem(&pool, hash_active, bob.id)
        .await
        .unwrap();
    assert!(matches!(
        r1,
        RedeemShareLinkOutcome::Joined(ref b) if b.board.id == b1.id && b.role == Role::Editor
    ));
    let r2 = ShareLinkRepo::redeem(&pool, hash_active, carol.id)
        .await
        .unwrap();
    assert!(matches!(
        r2,
        RedeemShareLinkOutcome::Joined(ref b) if b.board.id == b1.id && b.role == Role::Editor
    ));

    // Link now exhausted -> uniform InvalidOrUnavailable even for a new user.
    let r3 = ShareLinkRepo::redeem(&pool, hash_active, dave.id)
        .await
        .unwrap();
    assert_eq!(r3, RedeemShareLinkOutcome::InvalidOrUnavailable);

    // A fresh link on b1 still hits collaborator limit (3 on Free) for Dave.
    let hash_2 = [0x22_u8; 32];
    let link2 = ShareLinkRepo::create(
        &pool,
        CreateShareLink {
            board_id: b1.id,
            token_hash: hash_2,
            role: CollaboratorRole::Viewer,
            expires_at: None,
            max_uses: None,
            created_by: alice.id,
        },
    )
    .await
    .unwrap();
    let r4 = ShareLinkRepo::redeem(&pool, hash_2, dave.id).await.unwrap();
    assert_eq!(r4, RedeemShareLinkOutcome::CollaboratorLimitReached);

    // Revoking link2 yields InvalidOrUnavailable.
    assert!(ShareLinkRepo::revoke(&pool, b1.id, link2.id).await.unwrap());
    let r5 = ShareLinkRepo::redeem(&pool, hash_2, dave.id).await.unwrap();
    assert_eq!(r5, RedeemShareLinkOutcome::InvalidOrUnavailable);

    // Cannot remove owner; can remove Bob.
    assert_eq!(
        MemberRepo::remove_checked(&pool, b1.id, alice.id)
            .await
            .unwrap(),
        RemoveMemberOutcome::CannotRemoveOwner
    );
    assert_eq!(
        MemberRepo::remove_checked(&pool, b1.id, bob.id)
            .await
            .unwrap(),
        RemoveMemberOutcome::Removed
    );
}

#[tokio::test]
async fn blob_store_local_and_memory_round_trip_snapshots() {
    let board_id = BoardId::new_v7();
    let expected_key = format!("boards/{board_id}/snapshots/1700000000123.bin");
    assert_eq!(snapshot_key(board_id, 1_700_000_000_123), expected_key);

    // InMemory backend round-trip + missing key
    let mem = BlobStore::in_memory();
    mem.check_health(Duration::from_secs(2)).await.unwrap();
    let payload = bytes::Bytes::from_static(b"\x01\x02v2-snapshot-bytes");
    let key = mem
        .put_snapshot(board_id, 1_700_000_000_123, payload.clone())
        .await
        .unwrap();
    assert_eq!(key, expected_key);
    assert_eq!(mem.get_snapshot(&key).await.unwrap(), payload);
    assert!(matches!(
        mem.get_snapshot("boards/missing/snapshots/1.bin").await,
        Err(StoreError::NotFound)
    ));

    // LocalFileSystem backend via file:// URL
    let unique = format!(
        "inkroom-blob-test-{}-{}",
        std::process::id(),
        board_id.as_uuid()
    );
    let temp_dir = std::env::temp_dir().join(unique);
    let url = format!("file://{}", temp_dir.display());
    let local = BlobStore::from_url(&url).unwrap();
    local.check_health(Duration::from_secs(2)).await.unwrap();

    let local_key = local
        .put_snapshot(board_id, 1_700_000_000_456, payload.clone())
        .await
        .unwrap();
    assert_eq!(local.get_snapshot(&local_key).await.unwrap(), payload);
    assert!(temp_dir.join(&local_key).is_file());

    // Health check fails if backing directory is removed.
    std::fs::remove_dir_all(&temp_dir).unwrap();
    assert!(local.check_health(Duration::from_secs(2)).await.is_err());
}

#[sqlx::test(migrator = "inkroom_store::MIGRATOR")]
async fn board_updates_repo_appends_loads_and_compacts(pool: PgPool) {
    let alice = seed_user(&pool, "clerk_updates_alice", "Alice").await;
    let board = BoardRepo::create(
        &pool,
        CreateBoard {
            owner_id: alice.id,
            workspace_id: None,
            title: "Persisted Board".to_owned(),
            visibility: BoardVisibility::Private,
        },
    )
    .await
    .unwrap();

    let (initial_state, initial_tail) = BoardUpdatesRepo::load_persistence_state(&pool, board.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(initial_state.snapshot_key, None);
    assert_eq!(initial_state.snapshot_update_id, 0);
    assert_eq!(initial_state.effective_plan, PlanTier::Free);
    assert_eq!(initial_tail.len(), 0);

    let id1 = BoardUpdatesRepo::append_update(&pool, board.id, b"u1", 2)
        .await
        .unwrap();
    let id2 = BoardUpdatesRepo::append_update(&pool, board.id, b"u2", 5)
        .await
        .unwrap();
    assert!(id2 > id1);

    let (mid_state, mid_tail) = BoardUpdatesRepo::load_persistence_state(&pool, board.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(mid_state.object_count, 5);
    assert_eq!(mid_tail.len(), 2);
    assert_eq!(mid_tail[0].id, id1);
    assert_eq!(mid_tail[0].data.as_ref(), b"u1");
    assert_eq!(mid_tail[1].id, id2);
    assert_eq!(mid_tail[1].data.as_ref(), b"u2");

    // Compact through id1; id2 remains in tail.
    let key1 = snapshot_key(board.id, 1001);
    BoardUpdatesRepo::record_compaction(&pool, board.id, &key1, id1, 5, 128)
        .await
        .unwrap();

    let (after_state, after_tail) = BoardUpdatesRepo::load_persistence_state(&pool, board.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(after_state.snapshot_key.as_deref(), Some(key1.as_str()));
    assert_eq!(after_state.snapshot_update_id, id1);
    assert_eq!(after_state.size_bytes, 128);
    assert_eq!(after_tail.len(), 1);
    assert_eq!(after_tail[0].id, id2);
}

#[sqlx::test(migrator = "inkroom_store::MIGRATOR")]
async fn board_versions_repo_inserts_lists_finds_and_expires(pool: PgPool) {
    let alice = seed_user(&pool, "clerk_versions_alice", "Alice").await;
    sqlx::query("UPDATE users SET plan = 'team' WHERE id = $1")
        .bind(alice.id.as_uuid())
        .execute(&pool)
        .await
        .unwrap();

    let board = BoardRepo::create(
        &pool,
        CreateBoard {
            owner_id: alice.id,
            workspace_id: None,
            title: "Versioned Board".to_owned(),
            visibility: BoardVisibility::Private,
        },
    )
    .await
    .unwrap();

    let blob_store = BlobStore::in_memory();
    let v1_id = VersionId::new_v7();
    let v1_bytes = bytes::Bytes::from_static(b"v2-checkpoint-1");
    let v1_key = blob_store
        .put_version(board.id, v1_id, v1_bytes.clone())
        .await
        .unwrap();
    assert_eq!(v1_key, version_key(board.id, v1_id));

    let v1 = BoardVersionRepo::insert(
        &pool,
        &CreateBoardVersion {
            id: v1_id,
            board_id: board.id,
            kind: VersionKind::Manual,
            label: Some("Initial milestone".to_owned()),
            blob_key: v1_key.clone(),
            size_bytes: i64::try_from(v1_bytes.len()).unwrap(),
            object_count: 12,
            created_by: Some(alice.id),
        },
    )
    .await
    .unwrap();
    assert_eq!(v1.kind, VersionKind::Manual);
    assert_eq!(v1.label.as_deref(), Some("Initial milestone"));
    assert_eq!(v1.object_count, 12);

    let v2_id = VersionId::new_v7();
    let v2_bytes = bytes::Bytes::from_static(b"v2-checkpoint-2");
    let v2_key = blob_store
        .put_version(board.id, v2_id, v2_bytes.clone())
        .await
        .unwrap();
    let v2 = BoardVersionRepo::insert(
        &pool,
        &CreateBoardVersion {
            id: v2_id,
            board_id: board.id,
            kind: VersionKind::Auto,
            label: None,
            blob_key: v2_key,
            size_bytes: i64::try_from(v2_bytes.len()).unwrap(),
            object_count: 15,
            created_by: None,
        },
    )
    .await
    .unwrap();

    let listed = BoardVersionRepo::list_by_board(&pool, board.id, 50)
        .await
        .unwrap();
    assert_eq!(listed.len(), 2);
    assert_eq!(listed[0].id, v2.id);
    assert_eq!(listed[1].id, v1.id);

    let fetched = BoardVersionRepo::find_by_id(&pool, board.id, v1.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(fetched.blob_key, v1_key);
    assert_eq!(
        blob_store.get_snapshot(&fetched.blob_key).await.unwrap(),
        v1_bytes
    );

    // Backdate v1 beyond 30 days and verify expiration + deletion.
    let old_ts = OffsetDateTime::now_utc() - TimeDuration::days(31);
    sqlx::query("UPDATE board_versions SET created_at = $1 WHERE id = $2")
        .bind(old_ts)
        .bind(v1.id.as_uuid())
        .execute(&pool)
        .await
        .unwrap();

    let cutoff = OffsetDateTime::now_utc() - TimeDuration::days(30);
    let expired = BoardVersionRepo::list_expired(&pool, cutoff, 50)
        .await
        .unwrap();
    assert_eq!(expired.len(), 1);
    assert_eq!(expired[0].id, v1.id);

    let deleted = BoardVersionRepo::delete_by_ids(&pool, &[v1.id])
        .await
        .unwrap();
    assert_eq!(deleted, 1);

    let remaining = BoardVersionRepo::list_by_board(&pool, board.id, 50)
        .await
        .unwrap();
    assert_eq!(remaining.len(), 1);
    assert_eq!(remaining[0].id, v2.id);
}
