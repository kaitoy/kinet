-- Sign-up forms waiting for their email address to be confirmed. They belong to no tenant yet,
-- and are deleted when the confirmation link is used, or by a later sign-up once expired.
-- Never add this table to the powersync publication.
CREATE TABLE pending_signups (
    id UUID PRIMARY KEY,
    tenant_slug TEXT NOT NULL UNIQUE,
    organization_name TEXT NOT NULL,
    display_name TEXT NOT NULL,
    email TEXT NOT NULL,
    -- SHA-256 of the token in the confirmation link.
    token_hash TEXT NOT NULL UNIQUE,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    expires_at TIMESTAMPTZ NOT NULL
);

-- The resend limits look up requests for an address.
CREATE INDEX idx_pending_signups_email_created ON pending_signups (email, created_at);
