-- Idempotent local development seed data (synthetic test fixtures only; never real user data).

INSERT INTO users (id, clerk_user_id, display_name, avatar_url, plan)
VALUES
    (
        '01950000-0000-7000-8000-000000000001',
        'user_seed_owner_01',
        'Seed Owner',
        NULL,
        'pro'
    ),
    (
        '01950000-0000-7000-8000-000000000002',
        'user_seed_editor_02',
        'Seed Editor',
        NULL,
        'free'
    ),
    (
        '01950000-0000-7000-8000-000000000003',
        'user_seed_viewer_03',
        'Seed Viewer',
        NULL,
        'free'
    )
ON CONFLICT (clerk_user_id) DO NOTHING;

INSERT INTO boards (id, owner_id, workspace_id, title, visibility)
VALUES
    (
        '01950000-0000-7000-8000-000000000101',
        '01950000-0000-7000-8000-000000000001',
        NULL,
        'Seed Architecture Sketch',
        'private'
    ),
    (
        '01950000-0000-7000-8000-000000000102',
        '01950000-0000-7000-8000-000000000001',
        NULL,
        'Seed Public Read Board',
        'link_view'
    )
ON CONFLICT (id) DO NOTHING;

INSERT INTO board_members (board_id, user_id, role, invited_by)
VALUES
    (
        '01950000-0000-7000-8000-000000000101',
        '01950000-0000-7000-8000-000000000001',
        'owner',
        NULL
    ),
    (
        '01950000-0000-7000-8000-000000000101',
        '01950000-0000-7000-8000-000000000002',
        'editor',
        '01950000-0000-7000-8000-000000000001'
    ),
    (
        '01950000-0000-7000-8000-000000000101',
        '01950000-0000-7000-8000-000000000003',
        'viewer',
        '01950000-0000-7000-8000-000000000001'
    ),
    (
        '01950000-0000-7000-8000-000000000102',
        '01950000-0000-7000-8000-000000000001',
        'owner',
        NULL
    )
ON CONFLICT (board_id, user_id) DO NOTHING;
