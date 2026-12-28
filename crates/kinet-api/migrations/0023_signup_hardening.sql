-- Hardens self-service sign-up throttling and retention:
--   - canonical_email: lowercased/trimmed address with local-part `+tag` aliases stripped,
--     used for per-address rate-limiting, pending caps, and daily completed caps.
--   - client_ip: normalized client IP recorded at request time for per-IP hourly rate limits.
--   - completed_at: set when a sign-up link is redeemed instead of deleting the row, so
--     redeeming a link does not reset resend cooldowns or bypass daily completed-signup caps.
ALTER TABLE pending_signups
    ADD COLUMN canonical_email TEXT,
    ADD COLUMN client_ip TEXT,
    ADD COLUMN completed_at TIMESTAMPTZ;

UPDATE pending_signups
SET canonical_email = regexp_replace(lower(trim(email)), '^([^+@]+)\+[^@]*(@.*)$', '\1\2')
WHERE canonical_email IS NULL;

ALTER TABLE pending_signups
    ALTER COLUMN canonical_email SET NOT NULL;

-- Per-canonical-email resend cooldown, active pending lookup, and daily completed cap.
CREATE INDEX idx_pending_signups_canonical_email_created
    ON pending_signups (canonical_email, created_at);

CREATE INDEX idx_pending_signups_canonical_email_completed
    ON pending_signups (canonical_email, completed_at)
    WHERE completed_at IS NOT NULL;

-- Global hourly email cap.
CREATE INDEX idx_pending_signups_created_at
    ON pending_signups (created_at);

-- Per-client-IP hourly rate limit.
CREATE INDEX idx_pending_signups_client_ip_created
    ON pending_signups (client_ip, created_at)
    WHERE client_ip IS NOT NULL;

-- Indexed cleanup of expired uncompleted rows and aged-out completed rows (avoids full scans).
CREATE INDEX idx_pending_signups_uncompleted_expires
    ON pending_signups (expires_at)
    WHERE completed_at IS NULL;

CREATE INDEX idx_pending_signups_completed_at
    ON pending_signups (completed_at)
    WHERE completed_at IS NOT NULL;
