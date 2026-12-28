-- Email verification state for outbound notification emails (F6).
-- Existing migrated accounts are backfilled as verified using their creation timestamp.
ALTER TABLE users
    ADD COLUMN email_verified_at TIMESTAMPTZ;

UPDATE users
SET email_verified_at = created_at
WHERE email_verified_at IS NULL;

-- Single-use email verification tokens issued when an admin creates a user, changes a user's
-- email address, or when a user requests a fresh verification link.
-- Never add this table to the powersync publication.
CREATE TABLE email_verification_tokens (
    id UUID PRIMARY KEY,
    tenant_id UUID NOT NULL,
    user_id UUID NOT NULL,
    email TEXT NOT NULL,
    -- SHA-256 hex digest of the opaque verification token sent in the confirmation link.
    token_hash TEXT NOT NULL UNIQUE,
    expires_at TIMESTAMPTZ NOT NULL,
    consumed_at TIMESTAMPTZ,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    CONSTRAINT email_verification_tokens_user_fkey
        FOREIGN KEY (tenant_id, user_id) REFERENCES users (tenant_id, id) ON DELETE CASCADE
);

CREATE INDEX idx_email_verification_tokens_user_created
    ON email_verification_tokens (user_id, created_at DESC);

CREATE INDEX idx_email_verification_tokens_tenant_created
    ON email_verification_tokens (tenant_id, created_at DESC);

CREATE INDEX idx_email_verification_tokens_email_created
    ON email_verification_tokens (lower(trim(email)), created_at DESC);

-- Support per-tenant and per-recipient daily email quotas and per-tenant pending caps.
CREATE INDEX idx_notification_outbox_tenant_created
    ON notification_outbox (tenant_id, channel, created_at DESC);

CREATE INDEX idx_notification_outbox_tenant_recipient_created
    ON notification_outbox (tenant_id, channel, lower(trim(recipient)), created_at DESC);

CREATE INDEX idx_notification_outbox_tenant_pending
    ON notification_outbox (tenant_id, channel)
    WHERE status = 'pending';
