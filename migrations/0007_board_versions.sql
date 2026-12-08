-- 0007_board_versions.sql: Version history checkpoints, manual named versions, and pre-restore snapshots.

CREATE TABLE board_versions (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    board_id uuid NOT NULL REFERENCES boards(id) ON DELETE CASCADE,
    kind text NOT NULL CHECK (kind IN ('auto', 'manual', 'pre_restore')),
    label text NULL CHECK (label IS NULL OR char_length(label) BETWEEN 1 AND 120),
    blob_key text NOT NULL,
    size_bytes bigint NOT NULL DEFAULT 0 CHECK (size_bytes >= 0),
    object_count integer NOT NULL DEFAULT 0 CHECK (object_count >= 0),
    created_by uuid NULL REFERENCES users(id) ON DELETE SET NULL,
    created_at timestamptz NOT NULL DEFAULT now()
);

CREATE INDEX idx_board_versions_board_created
    ON board_versions (board_id, created_at DESC);

CREATE INDEX idx_board_versions_created_at
    ON board_versions (created_at);

CREATE INDEX idx_board_versions_created_by
    ON board_versions (created_by)
    WHERE created_by IS NOT NULL;

ALTER TABLE board_versions ENABLE ROW LEVEL SECURITY;

REVOKE ALL PRIVILEGES ON TABLE board_versions FROM PUBLIC;

DO $$
BEGIN
    IF EXISTS (SELECT 1 FROM pg_roles WHERE rolname = 'anon') THEN
        EXECUTE 'REVOKE ALL PRIVILEGES ON TABLE board_versions FROM anon';
    END IF;

    IF EXISTS (SELECT 1 FROM pg_roles WHERE rolname = 'authenticated') THEN
        EXECUTE 'REVOKE ALL PRIVILEGES ON TABLE board_versions FROM authenticated';
    END IF;
END
$$;
