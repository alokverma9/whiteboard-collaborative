-- 0006_share_links.sql: Share links table with hashed tokens, expiry, max uses, revocation, and self-contained RLS/revokes.

CREATE TABLE share_links (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    board_id uuid NOT NULL REFERENCES boards(id) ON DELETE CASCADE,
    token_hash bytea NOT NULL UNIQUE CHECK (octet_length(token_hash) = 32),
    role text NOT NULL CHECK (role IN ('editor', 'viewer')),
    expires_at timestamptz NULL,
    max_uses integer NULL CHECK (max_uses IS NULL OR max_uses >= 1),
    uses integer NOT NULL DEFAULT 0 CHECK (uses >= 0),
    created_by uuid NOT NULL REFERENCES users(id),
    created_at timestamptz NOT NULL DEFAULT now(),
    revoked_at timestamptz NULL
);

CREATE INDEX idx_share_links_board_id
    ON share_links (board_id);

CREATE INDEX idx_share_links_created_by
    ON share_links (created_by);

ALTER TABLE share_links ENABLE ROW LEVEL SECURITY;

REVOKE ALL PRIVILEGES ON TABLE share_links FROM PUBLIC;

DO $$
BEGIN
    IF EXISTS (SELECT 1 FROM pg_roles WHERE rolname = 'anon') THEN
        EXECUTE 'REVOKE ALL PRIVILEGES ON TABLE share_links FROM anon';
    END IF;

    IF EXISTS (SELECT 1 FROM pg_roles WHERE rolname = 'authenticated') THEN
        EXECUTE 'REVOKE ALL PRIVILEGES ON TABLE share_links FROM authenticated';
    END IF;
END
$$;
