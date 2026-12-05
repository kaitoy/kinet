CREATE EXTENSION IF NOT EXISTS pg_trgm;

CREATE SEQUENCE ticket_seq_incident START 1;
CREATE SEQUENCE ticket_seq_change_request START 1;
CREATE SEQUENCE ticket_seq_inquiry START 1;
CREATE SEQUENCE ticket_seq_problem START 1;
CREATE SEQUENCE ticket_seq_release START 1;
CREATE SEQUENCE ticket_seq_request START 1;

CREATE TABLE tickets (
    id UUID PRIMARY KEY,
    ticket_key TEXT UNIQUE NOT NULL,
    ticket_type TEXT NOT NULL CHECK (ticket_type IN ('incident', 'change_request', 'inquiry', 'problem', 'release', 'request')),
    title TEXT NOT NULL,
    description TEXT NOT NULL DEFAULT '',
    status TEXT NOT NULL,
    priority TEXT NOT NULL DEFAULT 'medium' CHECK (priority IN ('urgent', 'high', 'medium', 'low')),
    requester_id UUID REFERENCES users(id),
    requester_email TEXT,
    requester_name TEXT,
    assignee_id UUID REFERENCES users(id),
    details JSONB NOT NULL DEFAULT '{}'::jsonb,
    version INTEGER NOT NULL DEFAULT 1,
    is_archived BOOLEAN NOT NULL DEFAULT FALSE,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    closed_at TIMESTAMPTZ,
    CONSTRAINT tickets_requester_check CHECK (requester_id IS NOT NULL OR requester_email IS NOT NULL)
);

CREATE INDEX idx_tickets_active_updated ON tickets (is_archived, updated_at DESC);
CREATE INDEX idx_tickets_requester_type_created ON tickets (requester_id, ticket_type, created_at DESC);
CREATE INDEX idx_tickets_shadow_requester_email ON tickets (lower(trim(requester_email))) WHERE requester_id IS NULL;
CREATE INDEX idx_tickets_type_status_priority ON tickets (ticket_type, status, priority);
CREATE INDEX idx_tickets_title_trgm ON tickets USING GIN (title gin_trgm_ops);
CREATE INDEX idx_tickets_description_trgm ON tickets USING GIN (description gin_trgm_ops);

CREATE TABLE ticket_comments (
    id UUID PRIMARY KEY,
    ticket_id UUID NOT NULL REFERENCES tickets(id),
    author_id UUID NOT NULL REFERENCES users(id),
    visibility TEXT NOT NULL CHECK (visibility IN ('public', 'internal')),
    body TEXT NOT NULL,
    is_archived BOOLEAN NOT NULL DEFAULT FALSE,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX idx_ticket_comments_ticket_created ON ticket_comments (ticket_id, created_at ASC);
CREATE INDEX idx_ticket_comments_archived ON ticket_comments (is_archived);

CREATE TABLE ticket_links (
    id UUID PRIMARY KEY,
    source_ticket_id UUID NOT NULL REFERENCES tickets(id),
    target_ticket_id UUID NOT NULL REFERENCES tickets(id),
    link_type TEXT NOT NULL CHECK (link_type IN ('caused_by', 'resolved_by', 'included_in', 'duplicates', 'related_to')),
    created_by UUID NOT NULL REFERENCES users(id),
    is_archived BOOLEAN NOT NULL DEFAULT FALSE,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    UNIQUE (source_ticket_id, target_ticket_id, link_type),
    CHECK (source_ticket_id <> target_ticket_id)
);

CREATE INDEX idx_ticket_links_source ON ticket_links (source_ticket_id);
CREATE INDEX idx_ticket_links_target ON ticket_links (target_ticket_id);
CREATE INDEX idx_ticket_links_archived ON ticket_links (is_archived);

CREATE TABLE ticket_audit_logs (
    id UUID PRIMARY KEY,
    ticket_id UUID NOT NULL REFERENCES tickets(id),
    actor_id UUID NOT NULL REFERENCES users(id),
    action TEXT NOT NULL,
    diffs JSONB NOT NULL,
    request_id TEXT,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX idx_ticket_audit_logs_ticket_created ON ticket_audit_logs (ticket_id, created_at DESC);

DO $$
DECLARE
    tbl TEXT;
BEGIN
    IF EXISTS (SELECT 1 FROM pg_publication WHERE pubname = 'powersync') THEN
        FOREACH tbl IN ARRAY ARRAY['users', 'tickets', 'ticket_comments', 'ticket_links'] LOOP
            IF NOT EXISTS (
                SELECT 1
                FROM pg_publication_tables
                WHERE pubname = 'powersync'
                  AND schemaname = 'public'
                  AND tablename = tbl
            ) THEN
                EXECUTE format('ALTER PUBLICATION powersync ADD TABLE %I', tbl);
            END IF;
        END LOOP;
    END IF;
END
$$;
