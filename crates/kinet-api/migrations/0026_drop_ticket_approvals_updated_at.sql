-- Nothing reads it: `decided_at` and the audit log tell when a step changed.
ALTER TABLE ticket_approvals DROP COLUMN updated_at;
