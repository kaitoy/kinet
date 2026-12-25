ALTER TABLE notifications
    DROP CONSTRAINT IF EXISTS notifications_notification_type_check;

ALTER TABLE notifications
    ADD CONSTRAINT notifications_notification_type_check CHECK (
        notification_type IN (
            'ticket_created',
            'ticket_assigned',
            'ticket_group_assigned',
            'ticket_status_changed',
            'public_comment_added',
            'internal_comment_added',
            'priority_escalated'
        )
    );

CREATE TABLE smtp_settings (
    id UUID PRIMARY KEY CHECK (id = '00000000-0000-0000-0000-000000000001'),
    enabled BOOLEAN NOT NULL DEFAULT FALSE,
    host TEXT,
    port INTEGER NOT NULL DEFAULT 587 CHECK (port >= 1 AND port <= 65535),
    security TEXT NOT NULL DEFAULT 'starttls' CHECK (security IN ('none', 'starttls', 'ssl')),
    username TEXT,
    password_ciphertext TEXT,
    from_email TEXT,
    from_name TEXT,
    updated_by UUID REFERENCES users(id) ON DELETE SET NULL,
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

INSERT INTO smtp_settings (id)
VALUES ('00000000-0000-0000-0000-000000000001')
ON CONFLICT (id) DO NOTHING;

CREATE TABLE user_notification_preferences (
    user_id UUID NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    notification_type TEXT NOT NULL CHECK (
        notification_type IN (
            'ticket_created',
            'ticket_assigned',
            'ticket_group_assigned',
            'ticket_status_changed',
            'public_comment_added',
            'internal_comment_added',
            'priority_escalated'
        )
    ),
    email_enabled BOOLEAN NOT NULL DEFAULT TRUE,
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    PRIMARY KEY (user_id, notification_type)
);

CREATE TABLE notification_outbox (
    id UUID PRIMARY KEY,
    channel TEXT NOT NULL CHECK (channel IN ('email')),
    notification_id UUID REFERENCES notifications(id) ON DELETE SET NULL,
    ticket_id UUID REFERENCES tickets(id) ON DELETE SET NULL,
    recipient_user_id UUID REFERENCES users(id) ON DELETE SET NULL,
    notification_type TEXT NOT NULL CHECK (
        notification_type IN (
            'ticket_created',
            'ticket_assigned',
            'ticket_group_assigned',
            'ticket_status_changed',
            'public_comment_added',
            'internal_comment_added',
            'priority_escalated'
        )
    ),
    recipient TEXT NOT NULL,
    subject TEXT,
    payload JSONB NOT NULL DEFAULT '{}'::jsonb,
    status TEXT NOT NULL DEFAULT 'pending' CHECK (
        status IN ('pending', 'sending', 'sent', 'failed')
    ),
    attempts INTEGER NOT NULL DEFAULT 0 CHECK (attempts >= 0),
    max_attempts INTEGER NOT NULL DEFAULT 9 CHECK (max_attempts >= 1),
    next_attempt_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    lease_expires_at TIMESTAMPTZ,
    last_error TEXT,
    sent_at TIMESTAMPTZ,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX idx_notification_outbox_channel_due
    ON notification_outbox (channel, status, next_attempt_at ASC, created_at ASC);

CREATE INDEX idx_notification_outbox_channel_sending_lease
    ON notification_outbox (channel, lease_expires_at)
    WHERE status = 'sending';

CREATE INDEX idx_notification_outbox_created
    ON notification_outbox (created_at DESC, id DESC);

CREATE INDEX idx_notification_outbox_ticket_id
    ON notification_outbox (ticket_id);

CREATE INDEX idx_notification_outbox_notification_id
    ON notification_outbox (notification_id);
