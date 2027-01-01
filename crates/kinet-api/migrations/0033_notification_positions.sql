-- Position of a notification in the order in which transactions become visible. MCP event streams
-- read notifications by `(xact_id, id)` and stop before the oldest transaction still running, so
-- that one which commits late is never skipped; `id` and `created_at` are set before the commit.
-- Existing rows all get the ID of this migration's transaction.
ALTER TABLE notifications
    ADD COLUMN xact_id XID8 NOT NULL DEFAULT pg_current_xact_id();

CREATE INDEX idx_notifications_user_position ON notifications (user_id, xact_id, id);
