-- Admin-defined saved ticket list filters shown as queues in the Operator Workbench sidebar.
CREATE TABLE ticket_queues (
    id UUID PRIMARY KEY,
    name TEXT NOT NULL,
    description TEXT NOT NULL DEFAULT '',
    -- NULL for queues shown to every operator; otherwise shown only to this group's members.
    group_id UUID REFERENCES user_groups(id) ON DELETE CASCADE,
    -- Subset of the workbench list filters; the API validates the allowed keys.
    filter_definition JSONB NOT NULL DEFAULT '{}',
    display_order INTEGER NOT NULL DEFAULT 0,
    is_active BOOLEAN NOT NULL DEFAULT TRUE,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

DO $$
BEGIN
    IF EXISTS (SELECT 1 FROM pg_publication WHERE pubname = 'powersync')
       AND NOT EXISTS (
           SELECT 1
           FROM pg_publication_tables
           WHERE pubname = 'powersync'
             AND schemaname = 'public'
             AND tablename = 'ticket_queues'
       ) THEN
        ALTER PUBLICATION powersync ADD TABLE ticket_queues;
    END IF;
END
$$;
