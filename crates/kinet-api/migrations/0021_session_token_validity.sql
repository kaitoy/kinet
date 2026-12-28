-- Track per-user token version so access tokens issued before deactivation,
-- demotion, password reset, tenant disablement, or reuse detection are rejected immediately.
ALTER TABLE users
    ADD COLUMN token_version BIGINT NOT NULL DEFAULT 0;
