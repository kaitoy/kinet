-- Server-side session state of super admins: the tenant they browse read-only, or the
-- impersonation they are acting through. Each refresh carries it over to the rotated token.
ALTER TABLE refresh_tokens ADD COLUMN selected_tenant_id UUID REFERENCES tenants(id);
ALTER TABLE refresh_tokens ADD COLUMN impersonation_event_id UUID REFERENCES impersonation_events(id);

CREATE INDEX idx_refresh_tokens_impersonation_event
    ON refresh_tokens (impersonation_event_id) WHERE impersonation_event_id IS NOT NULL;
