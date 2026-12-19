-- File attachment metadata for tickets and comments. Binary payloads live in S3-compatible
-- object storage under `storage_key`; only this metadata is replicated through PowerSync.
CREATE TABLE ticket_attachments (
    id UUID PRIMARY KEY,
    ticket_id UUID NOT NULL REFERENCES tickets(id),
    -- Soft reference: operator comments are created optimistically through the PowerSync
    -- upload queue and may not exist server-side yet when their files are uploaded.
    comment_id UUID,
    uploaded_by UUID NOT NULL REFERENCES users(id),
    visibility TEXT NOT NULL CHECK (visibility IN ('public', 'internal')),
    filename TEXT NOT NULL,
    content_type TEXT NOT NULL,
    size_bytes BIGINT NOT NULL CHECK (size_bytes >= 0),
    storage_key TEXT NOT NULL UNIQUE,
    sha256 TEXT NOT NULL,
    is_archived BOOLEAN NOT NULL DEFAULT FALSE,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX idx_ticket_attachments_ticket_created ON ticket_attachments (ticket_id, created_at ASC);
CREATE INDEX idx_ticket_attachments_archived ON ticket_attachments (is_archived);

DO $$
BEGIN
    IF EXISTS (SELECT 1 FROM pg_publication WHERE pubname = 'powersync')
       AND NOT EXISTS (
           SELECT 1
           FROM pg_publication_tables
           WHERE pubname = 'powersync'
             AND schemaname = 'public'
             AND tablename = 'ticket_attachments'
       ) THEN
        ALTER PUBLICATION powersync ADD TABLE ticket_attachments;
    END IF;
END
$$;
