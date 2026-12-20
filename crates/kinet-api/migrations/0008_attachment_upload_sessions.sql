-- Ephemeral state for in-progress chunked multipart attachment uploads.
-- Intentionally kept server-side only and excluded from client replication.
CREATE TABLE attachment_upload_sessions (
    id UUID PRIMARY KEY,
    ticket_id UUID NOT NULL REFERENCES tickets(id),
    comment_id UUID,
    uploaded_by UUID NOT NULL REFERENCES users(id),
    workspace TEXT NOT NULL CHECK (workspace IN ('ops', 'portal')),
    visibility TEXT NOT NULL CHECK (visibility IN ('public', 'internal')),
    filename TEXT NOT NULL,
    content_type TEXT NOT NULL,
    expected_size_bytes BIGINT NOT NULL CHECK (expected_size_bytes > 0),
    part_size_bytes INTEGER NOT NULL CHECK (part_size_bytes > 0),
    total_parts INTEGER NOT NULL CHECK (total_parts > 0),
    storage_key TEXT NOT NULL UNIQUE,
    multipart_upload_id TEXT NOT NULL,
    next_part_number INTEGER NOT NULL DEFAULT 1 CHECK (next_part_number >= 1),
    uploaded_bytes BIGINT NOT NULL DEFAULT 0 CHECK (uploaded_bytes >= 0),
    part_etags JSONB NOT NULL DEFAULT '[]'::jsonb,
    sha256_state BYTEA NOT NULL CHECK (octet_length(sha256_state) = 32),
    final_sha256 TEXT,
    last_part_sha256 TEXT,
    expires_at TIMESTAMPTZ NOT NULL,
    gc_claimed_until TIMESTAMPTZ,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX idx_attachment_upload_sessions_expires_at
    ON attachment_upload_sessions (expires_at);
CREATE INDEX idx_attachment_upload_sessions_owner
    ON attachment_upload_sessions (uploaded_by, ticket_id);
