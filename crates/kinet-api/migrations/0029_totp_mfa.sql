-- TOTP multi-factor authentication (MFA) state on users and tenant-level enforcement flag.
ALTER TABLE users
    ADD COLUMN totp_enabled BOOLEAN NOT NULL DEFAULT FALSE,
    ADD COLUMN totp_secret TEXT,
    ADD COLUMN totp_last_step BIGINT,
    ADD COLUMN totp_device_epoch BIGINT NOT NULL DEFAULT 0,
    ADD CONSTRAINT users_totp_secret_requires_enabled CHECK (totp_secret IS NULL OR totp_enabled = TRUE);

ALTER TABLE tenants
    ADD COLUMN require_mfa BOOLEAN NOT NULL DEFAULT FALSE;
