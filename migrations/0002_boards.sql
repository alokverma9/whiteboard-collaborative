-- 0002_boards.sql: Boards and board membership ACLs.

CREATE TABLE boards (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    owner_id uuid NOT NULL REFERENCES users(id),
    workspace_id uuid NULL,
    title text NOT NULL CHECK (char_length(title) BETWEEN 1 AND 120),
    visibility text NOT NULL DEFAULT 'private' CHECK (visibility IN ('private', 'link_view', 'link_edit')),
    snapshot_key text NULL,
    snapshot_update_id bigint NOT NULL DEFAULT 0 CHECK (snapshot_update_id >= 0),
    object_count integer NOT NULL DEFAULT 0 CHECK (object_count >= 0),
    size_bytes bigint NOT NULL DEFAULT 0 CHECK (size_bytes >= 0),
    schema_version smallint NOT NULL DEFAULT 1 CHECK (schema_version >= 1),
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now(),
    last_active_at timestamptz NOT NULL DEFAULT now(),
    deleted_at timestamptz NULL
);

CREATE INDEX idx_boards_owner_active
    ON boards (owner_id)
    WHERE deleted_at IS NULL;

CREATE INDEX idx_boards_workspace_active
    ON boards (workspace_id)
    WHERE deleted_at IS NULL;

CREATE TABLE board_members (
    board_id uuid NOT NULL REFERENCES boards(id) ON DELETE CASCADE,
    user_id uuid NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    role text NOT NULL CHECK (role IN ('owner', 'editor', 'viewer')),
    invited_by uuid NULL REFERENCES users(id) ON DELETE SET NULL,
    created_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (board_id, user_id)
);

CREATE UNIQUE INDEX idx_board_members_one_owner
    ON board_members (board_id)
    WHERE role = 'owner';

CREATE INDEX idx_board_members_user_id
    ON board_members (user_id);

CREATE INDEX idx_board_members_invited_by
    ON board_members (invited_by)
    WHERE invited_by IS NOT NULL;
