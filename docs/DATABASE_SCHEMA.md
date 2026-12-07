# DATABASE_SCHEMA

Plain PostgreSQL 17, no extensions required (works on local `postgres:17-alpine` and Supabase).
Conventions: `uuid` PKs generated app-side as UUIDv7 (DB default `gen_random_uuid()` as fallback), `timestamptz` everywhere,
`text` + `CHECK` instead of enums (D-012), snake_case, every FK indexed, soft delete via `deleted_at` where noted.
Migrations: `migrations/NNNN_name.sql`, forward-only, run by `inkroom-server migrate`.

## Tables

### users
| Column | Type | Notes |
|---|---|---|
| id | uuid PK | |
| clerk_user_id | text NOT NULL UNIQUE | Clerk `sub` |
| display_name | text NOT NULL | from session-token claim, default 'Anonymous' |
| avatar_url | text NULL | |
| plan | text NOT NULL DEFAULT 'free' | CHECK in (free, pro, team, enterprise) |
| created_at, updated_at | timestamptz | |
| deleted_at | timestamptz NULL | account deletion (P19) |

No email stored (data minimization).

### workspaces (P17)
`id uuid PK`, `name text`, `slug text UNIQUE`, `owner_id → users`, `plan text DEFAULT 'free'`, `created_at`, `updated_at`.

### workspace_members (P17)
PK `(workspace_id, user_id)`, `role text CHECK in ('admin','member')`, `created_at`.

### boards
| Column | Type | Notes |
|---|---|---|
| id | uuid PK | |
| owner_id | uuid → users NOT NULL | |
| workspace_id | uuid → workspaces NULL | |
| title | text NOT NULL | 1–120 chars |
| visibility | text NOT NULL DEFAULT 'private' | CHECK in (private, link_view, link_edit) |
| snapshot_key | text NULL | object-store key of latest snapshot (V2) |
| snapshot_update_id | bigint NOT NULL DEFAULT 0 | highest `board_updates.id` folded into snapshot |
| object_count | integer NOT NULL DEFAULT 0 | updated on flush |
| size_bytes | bigint NOT NULL DEFAULT 0 | encoded size, updated on snapshot |
| schema_version | smallint NOT NULL DEFAULT 1 | |
| created_at, updated_at, last_active_at | timestamptz | |
| deleted_at | timestamptz NULL | soft delete; purge job later |

Indexes: `(owner_id) WHERE deleted_at IS NULL`, `(workspace_id) WHERE deleted_at IS NULL`.

### board_members
PK `(board_id, user_id)`, `role text CHECK in ('owner','editor','viewer')`, `invited_by uuid NULL`, `created_at`.
Exactly one `owner` per board (partial unique index on `(board_id) WHERE role='owner'`). Index `(user_id)`.

### share_links
`id uuid PK`, `board_id`, `token_hash bytea NOT NULL UNIQUE` (SHA-256 of a 256-bit random token; plaintext never stored),
`role text CHECK in ('editor','viewer')`, `expires_at timestamptz NULL`, `max_uses int NULL`, `uses int DEFAULT 0`,
`created_by`, `created_at`, `revoked_at NULL`. Index `(board_id)`.

### board_updates (append-only log, compacted)
`id bigint GENERATED ALWAYS AS IDENTITY PK`, `board_id uuid`, `data bytea NOT NULL` (merged Yjs update V2), `created_at`.
Index `(board_id, id)`. Rows with `id <= boards.snapshot_update_id` are deleted after each snapshot.

### board_versions (P14)
`id uuid PK`, `board_id`, `kind text CHECK in ('auto','manual','pre_restore')`, `label text NULL`, `blob_key text NOT NULL`,
`size_bytes bigint`, `object_count int`, `created_by uuid NULL`, `created_at`. Index `(board_id, created_at DESC)`.

### audit_log (P17)
`id bigint identity PK`, `actor_id uuid NULL`, `workspace_id uuid NULL`, `board_id uuid NULL`, `action text NOT NULL`
(e.g. `member.added`, `board.deleted`, `version.restored`), `metadata jsonb NOT NULL DEFAULT '{}'`, `created_at`.
Never store tokens, doc contents or IP addresses. Index `(workspace_id, created_at DESC)`.

### billing_accounts (P17)
`id uuid PK`, `subject_type text CHECK in ('user','workspace')`, `subject_id uuid`, `stripe_customer_id text UNIQUE`,
`stripe_subscription_id text NULL`, `status text`, `plan text`, `current_period_end timestamptz NULL`, `updated_at`.
UNIQUE `(subject_type, subject_id)`.

### webhook_events (P17)
`id text PK` (Stripe event id), `type text`, `processed_at timestamptz`. Used for idempotency.

## Relationships

```
users 1─* boards (owner)         users *─* boards via board_members
boards 1─* board_updates         boards 1─* board_versions      boards 1─* share_links
workspaces 1─* boards            workspaces *─* users via workspace_members
```

## Security (every migration)

1. `ALTER TABLE … ENABLE ROW LEVEL SECURITY;` on **every** table, with **no policies** (deny-all for non-owner roles).
2. A migration guarded by `DO $$ … IF EXISTS (SELECT 1 FROM pg_roles WHERE rolname='anon') …$$` revokes all privileges on
   all tables/sequences from `anon` and `authenticated` (these roles exist on Supabase, not locally).
3. Production uses a dedicated least-privilege role `inkroom_app` (DML only, no DDL). Migrations run with a separate role.
4. Foreign keys `ON DELETE CASCADE` only where children are meaningless without the parent (updates, versions, links, members).

## Plan resolution

`effective_plan(board) = workspace.plan if board.workspace_id else owner.plan` (see `inkroom-core::plans`).
Downgrade never deletes data: boards above the new limit become read-only for creation/edit until under limit or upgraded.

## Migration order

| # | Migration | Phase |
|---|---|---|
| 0001 | users | P02 |
| 0002 | boards, board_members | P02 |
| 0003 | board_updates | P02 (used from P09) |
| 0005 | RLS + role revokes (initial tables) | P02 |
| 0006 | share_links + self-contained RLS/revokes | P04 (see `D-022`) |
| 0007 | board_versions | P14 |
| 0008 | workspaces, workspace_members, audit_log | P17 |
| 0009 | billing_accounts, webhook_events | P17 |
