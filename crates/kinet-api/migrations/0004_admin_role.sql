ALTER TABLE users DROP CONSTRAINT IF EXISTS users_role_check;
ALTER TABLE users
    ADD CONSTRAINT users_role_check CHECK (role IN ('admin', 'operator', 'requester'));

CREATE INDEX IF NOT EXISTS idx_users_role_is_active ON users (role, is_active);
CREATE INDEX IF NOT EXISTS idx_users_created_at ON users (created_at DESC, id DESC);
