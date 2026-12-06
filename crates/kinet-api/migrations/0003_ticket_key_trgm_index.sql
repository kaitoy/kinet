CREATE INDEX IF NOT EXISTS idx_tickets_ticket_key_trgm
    ON tickets USING GIN (ticket_key gin_trgm_ops);
