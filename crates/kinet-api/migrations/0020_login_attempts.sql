-- Tracks failed login attempts per account and per client IP for brute-force protection.
-- Never add this table to the powersync publication.
CREATE TABLE login_attempts (
    scope TEXT NOT NULL CHECK (scope IN ('account', 'ip')),
    scope_key TEXT NOT NULL,
    failed_count INTEGER NOT NULL DEFAULT 0 CHECK (failed_count >= 0),
    window_started_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    last_failed_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    locked_until TIMESTAMPTZ,
    expires_at TIMESTAMPTZ NOT NULL,
    PRIMARY KEY (scope, scope_key)
);

-- Supports efficient cleanup of expired login attempt rows.
CREATE INDEX idx_login_attempts_expires_at ON login_attempts (expires_at);
