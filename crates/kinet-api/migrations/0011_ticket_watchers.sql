-- Ticket watchers (operators/admins following a ticket) and request participants (email
-- addresses a requester shared a portal ticket with). Participants are stored by normalized
-- email whether or not an account uses it, so the portal never reveals which addresses have
-- accounts; a requester reaches the ticket while their account email matches. The API
-- enforces which users may watch.
CREATE TABLE ticket_watchers (
    id UUID PRIMARY KEY,
    ticket_id UUID NOT NULL REFERENCES tickets(id),
    user_id UUID REFERENCES users(id),
    email TEXT,
    role TEXT NOT NULL CHECK (role IN ('watcher', 'participant')),
    -- Mirrors the ticket's archive state; removing a watcher deletes the row.
    is_archived BOOLEAN NOT NULL DEFAULT FALSE,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    CHECK (
        (role = 'watcher' AND user_id IS NOT NULL AND email IS NULL)
        OR (role = 'participant' AND user_id IS NULL AND email IS NOT NULL)
    ),
    UNIQUE (ticket_id, user_id),
    UNIQUE (ticket_id, email)
);

CREATE INDEX idx_ticket_watchers_user_id ON ticket_watchers (user_id);
CREATE INDEX idx_ticket_watchers_email ON ticket_watchers (email);

DO $$
BEGIN
    IF EXISTS (SELECT 1 FROM pg_publication WHERE pubname = 'powersync')
       AND NOT EXISTS (
           SELECT 1
           FROM pg_publication_tables
           WHERE pubname = 'powersync'
             AND schemaname = 'public'
             AND tablename = 'ticket_watchers'
       ) THEN
        ALTER PUBLICATION powersync ADD TABLE ticket_watchers;
    END IF;
END
$$;
