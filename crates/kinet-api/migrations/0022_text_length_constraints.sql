-- Enforce upper bounds on user-supplied ticket and comment text columns as a
-- database-level backstop for API validation (F2, F5, F10, F11, F20, F22).
ALTER TABLE tickets
    ADD CONSTRAINT tickets_title_max_length CHECK (char_length(title) <= 500),
    ADD CONSTRAINT tickets_description_max_length CHECK (char_length(description) <= 50000);

ALTER TABLE ticket_comments
    ADD CONSTRAINT ticket_comments_body_max_length CHECK (char_length(body) <= 20000);

-- Support fast per-ticket comment quota counts (F11) and batched notification
-- retention purges (F19).
CREATE INDEX idx_ticket_comments_tenant_ticket
    ON ticket_comments (tenant_id, ticket_id);

CREATE INDEX idx_notifications_created_at
    ON notifications (created_at);
