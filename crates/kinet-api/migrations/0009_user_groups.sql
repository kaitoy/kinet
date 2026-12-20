-- Operator user groups used as ticket assignment groups.
CREATE TABLE user_groups (
    id UUID PRIMARY KEY,
    name TEXT NOT NULL,
    slug TEXT NOT NULL UNIQUE CHECK (slug ~ '^[a-z0-9]+(-[a-z0-9]+)*$'),
    description TEXT NOT NULL DEFAULT '',
    is_active BOOLEAN NOT NULL DEFAULT TRUE,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

-- Membership is limited to operator/admin users; the API enforces the role check.
CREATE TABLE user_group_members (
    id UUID PRIMARY KEY,
    group_id UUID NOT NULL REFERENCES user_groups(id) ON DELETE CASCADE,
    user_id UUID NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    UNIQUE (group_id, user_id)
);

CREATE INDEX idx_user_group_members_user_id ON user_group_members (user_id);

ALTER TABLE tickets ADD COLUMN assignee_group_id UUID REFERENCES user_groups(id);

CREATE INDEX idx_tickets_assignee_group_id ON tickets (assignee_group_id);

DO $$
DECLARE
    tbl TEXT;
BEGIN
    IF EXISTS (SELECT 1 FROM pg_publication WHERE pubname = 'powersync') THEN
        FOREACH tbl IN ARRAY ARRAY['user_groups', 'user_group_members'] LOOP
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
