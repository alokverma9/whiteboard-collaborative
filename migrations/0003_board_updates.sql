-- 0003_board_updates.sql: Append-only CRDT update log (compacted after snapshots).

CREATE TABLE board_updates (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    board_id uuid NOT NULL REFERENCES boards(id) ON DELETE CASCADE,
    data bytea NOT NULL,
    created_at timestamptz NOT NULL DEFAULT now()
);

CREATE INDEX idx_board_updates_board_id_id
    ON board_updates (board_id, id);
