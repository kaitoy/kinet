-- API keys for scripts and monitoring tools. Each key acts as its own service account: a user that
-- no one can sign in as, and that is not an operator to assign, notify or ask for approval.
ALTER TABLE users DROP CONSTRAINT users_role_check;
ALTER TABLE users ADD CONSTRAINT users_role_check
    CHECK (role IN ('super_admin', 'admin', 'operator', 'requester', 'service'));

CREATE TABLE api_keys (
    id UUID PRIMARY KEY,
    tenant_id UUID NOT NULL REFERENCES tenants (id),
    name TEXT NOT NULL,
    -- Start of the key, to recognize it by. The key itself is stored as a SHA-256 hash only.
    key_prefix TEXT NOT NULL,
    key_hash TEXT NOT NULL UNIQUE,
    service_user_id UUID NOT NULL UNIQUE,
    scopes TEXT[] NOT NULL CONSTRAINT api_keys_scopes_check
        CHECK (cardinality(scopes) > 0 AND scopes <@ ARRAY['tickets:read', 'tickets:write']),
    expires_at TIMESTAMPTZ,
    last_used_at TIMESTAMPTZ,
    revoked_at TIMESTAMPTZ,
    created_by UUID NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    UNIQUE (tenant_id, id),
    FOREIGN KEY (tenant_id, service_user_id) REFERENCES users (tenant_id, id),
    FOREIGN KEY (tenant_id, created_by) REFERENCES users (tenant_id, id)
);

CREATE INDEX idx_api_keys_tenant_created ON api_keys (tenant_id, created_at DESC);

CREATE TABLE api_key_audit_logs (
    id UUID PRIMARY KEY,
    tenant_id UUID NOT NULL,
    api_key_id UUID NOT NULL,
    actor_id UUID NOT NULL,
    action TEXT NOT NULL CHECK (action IN ('created', 'rotated', 'revoked')),
    diffs JSONB NOT NULL,
    request_id TEXT,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    FOREIGN KEY (tenant_id, api_key_id) REFERENCES api_keys (tenant_id, id),
    FOREIGN KEY (tenant_id, actor_id) REFERENCES users (tenant_id, id)
);

CREATE INDEX idx_api_key_audit_logs_tenant_created
    ON api_key_audit_logs (tenant_id, created_at DESC);
