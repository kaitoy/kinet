-- Replace the full boolean index on ticket_attachments(is_archived) with a partial index
-- covering only active (non-archived) rows, matching the PowerSync sync rule and archive sweep.
DROP INDEX IF EXISTS idx_ticket_attachments_archived;
CREATE INDEX idx_ticket_attachments_archived
    ON ticket_attachments (ticket_id)
    WHERE is_archived = FALSE;
