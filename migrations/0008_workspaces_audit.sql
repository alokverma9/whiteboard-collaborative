-- 0008_workspaces_audit.sql: Team workspaces, membership, board FK, and audit log.

CREATE TABLE workspaces (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    name text NOT NULL CHECK (char_length(name) BETWEEN 1 AND 120),
    slug text NOT NULL UNIQUE CHECK (char_length(slug) BETWEEN 1 AND 64),
    owner_id uuid NOT NULL REFERENCES users(id),
    plan text NOT NULL DEFAULT 'free' CHECK (plan IN ('free', 'pro', 'team', 'enterprise')),
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now()
);

CREATE INDEX idx_workspaces_owner_id
    ON workspaces (owner_id);

CREATE TABLE workspace_members (
    workspace_id uuid NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE,
    user_id uuid NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    role text NOT NULL CHECK (role IN ('admin', 'member')),
    created_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (workspace_id, user_id)
);

CREATE INDEX idx_workspace_members_user_id
    ON workspace_members (user_id);

ALTER TABLE boards
    ADD CONSTRAINT fk_boards_workspace
    FOREIGN KEY (workspace_id) REFERENCES workspaces(id) ON DELETE SET NULL;

CREATE TABLE audit_log (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    actor_id uuid NULL REFERENCES users(id) ON DELETE SET NULL,
    workspace_id uuid NULL REFERENCES workspaces(id) ON DELETE CASCADE,
    board_id uuid NULL REFERENCES boards(id) ON DELETE SET NULL,
    action text NOT NULL CHECK (char_length(action) BETWEEN 1 AND 120),
    metadata jsonb NOT NULL DEFAULT '{}',
    created_at timestamptz NOT NULL DEFAULT now()
);

CREATE INDEX idx_audit_log_workspace_created
    ON audit_log (workspace_id, created_at DESC);

CREATE INDEX idx_audit_log_board_created
    ON audit_log (board_id, created_at DESC)
    WHERE board_id IS NOT NULL;

ALTER TABLE workspaces ENABLE ROW LEVEL SECURITY;
ALTER TABLE workspace_members ENABLE ROW LEVEL SECURITY;
ALTER TABLE audit_log ENABLE ROW LEVEL SECURITY;

REVOKE ALL PRIVILEGES ON TABLE workspaces, workspace_members, audit_log FROM PUBLIC;
REVOKE ALL PRIVILEGES ON SEQUENCE audit_log_id_seq FROM PUBLIC;

DO $$
BEGIN
    IF EXISTS (SELECT 1 FROM pg_roles WHERE rolname = 'anon') THEN
        EXECUTE 'REVOKE ALL PRIVILEGES ON TABLE workspaces, workspace_members, audit_log FROM anon';
        EXECUTE 'REVOKE ALL PRIVILEGES ON SEQUENCE audit_log_id_seq FROM anon';
    END IF;

    IF EXISTS (SELECT 1 FROM pg_roles WHERE rolname = 'authenticated') THEN
        EXECUTE 'REVOKE ALL PRIVILEGES ON TABLE workspaces, workspace_members, audit_log FROM authenticated';
        EXECUTE 'REVOKE ALL PRIVILEGES ON SEQUENCE audit_log_id_seq FROM authenticated';
    END IF;
END
$$;
