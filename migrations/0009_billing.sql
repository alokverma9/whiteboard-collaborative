-- 0009_billing.sql: Stripe billing accounts and webhook idempotency log.

CREATE TABLE billing_accounts (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    subject_type text NOT NULL CHECK (subject_type IN ('user', 'workspace')),
    subject_id uuid NOT NULL,
    stripe_customer_id text NOT NULL UNIQUE,
    stripe_subscription_id text NULL,
    status text NOT NULL DEFAULT 'active',
    plan text NOT NULL DEFAULT 'free' CHECK (plan IN ('free', 'pro', 'team', 'enterprise')),
    current_period_end timestamptz NULL,
    updated_at timestamptz NOT NULL DEFAULT now(),
    UNIQUE (subject_type, subject_id)
);

CREATE INDEX idx_billing_accounts_subscription
    ON billing_accounts (stripe_subscription_id)
    WHERE stripe_subscription_id IS NOT NULL;

CREATE TABLE webhook_events (
    id text PRIMARY KEY,
    type text NOT NULL,
    processed_at timestamptz NOT NULL DEFAULT now()
);

ALTER TABLE billing_accounts ENABLE ROW LEVEL SECURITY;
ALTER TABLE webhook_events ENABLE ROW LEVEL SECURITY;

REVOKE ALL PRIVILEGES ON TABLE billing_accounts, webhook_events FROM PUBLIC;

DO $$
BEGIN
    IF EXISTS (SELECT 1 FROM pg_roles WHERE rolname = 'anon') THEN
        EXECUTE 'REVOKE ALL PRIVILEGES ON TABLE billing_accounts, webhook_events FROM anon';
    END IF;

    IF EXISTS (SELECT 1 FROM pg_roles WHERE rolname = 'authenticated') THEN
        EXECUTE 'REVOKE ALL PRIVILEGES ON TABLE billing_accounts, webhook_events FROM authenticated';
    END IF;
END
$$;
