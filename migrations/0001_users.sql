-- 0001_users.sql: Core user accounts (minimal PII; no email stored).

CREATE TABLE users (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    clerk_user_id text NOT NULL UNIQUE CHECK (char_length(clerk_user_id) > 0),
    display_name text NOT NULL DEFAULT 'Anonymous' CHECK (char_length(display_name) > 0),
    avatar_url text NULL,
    plan text NOT NULL DEFAULT 'free' CHECK (plan IN ('free', 'pro', 'team', 'enterprise')),
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now(),
    deleted_at timestamptz NULL
);
