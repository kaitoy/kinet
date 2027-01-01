-- Monitoring alerts that open Incident tickets.
ALTER TABLE api_keys DROP CONSTRAINT api_keys_scopes_check;
ALTER TABLE api_keys ADD CONSTRAINT api_keys_scopes_check
    CHECK (cardinality(scopes) > 0
           AND scopes <@ ARRAY['tickets:read', 'tickets:write', 'alerts:ingest']);
ALTER TABLE api_key_audit_logs DROP CONSTRAINT api_key_audit_logs_action_check;
ALTER TABLE api_key_audit_logs ADD CONSTRAINT api_key_audit_logs_action_check
    CHECK (action IN ('created', 'updated', 'rotated', 'revoked'));

-- How the alerts sent with one API key are read and handled. The key names and ends the integration.
CREATE TABLE alert_integrations (
    id UUID PRIMARY KEY,
    tenant_id UUID NOT NULL,
    api_key_id UUID NOT NULL UNIQUE,
    source TEXT NOT NULL CHECK (source IN ('alertmanager', 'grafana', 'datadog', 'generic')),
    -- Severity of the alert, in lower case, to { priority, severity } of the ticket.
    severity_map JSONB NOT NULL,
    on_resolve TEXT NOT NULL CHECK (on_resolve IN ('none', 'comment', 'transition')),
    resolve_status TEXT,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    UNIQUE (tenant_id, id),
    CHECK ((on_resolve = 'transition') = (resolve_status IS NOT NULL)),
    FOREIGN KEY (tenant_id, api_key_id) REFERENCES api_keys (tenant_id, id)
);

-- The alert behind a ticket. An alert that fires again after its ticket was closed gets a new ticket
-- and a new row, so the latest row of a fingerprint is the current one.
CREATE TABLE ticket_external_refs (
    ticket_id UUID PRIMARY KEY,
    tenant_id UUID NOT NULL,
    integration_id UUID NOT NULL,
    -- Name and source of the integration, which never change, so that the workbench can show them
    -- without syncing the integrations and their keys.
    integration_name TEXT NOT NULL,
    source TEXT NOT NULL,
    fingerprint TEXT NOT NULL CHECK (char_length(fingerprint) <= 500),
    url TEXT,
    -- As last reported.
    severity TEXT,
    occurrence_count INTEGER NOT NULL DEFAULT 1,
    last_fired_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    resolved_at TIMESTAMPTZ,
    is_archived BOOLEAN NOT NULL DEFAULT FALSE,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    FOREIGN KEY (tenant_id, ticket_id) REFERENCES tickets (tenant_id, id) ON DELETE CASCADE,
    FOREIGN KEY (tenant_id, integration_id) REFERENCES alert_integrations (tenant_id, id)
);

CREATE INDEX idx_ticket_external_refs_fingerprint
    ON ticket_external_refs (integration_id, fingerprint, created_at DESC);

DO $$
BEGIN
    IF EXISTS (SELECT 1 FROM pg_publication WHERE pubname = 'powersync') THEN
        ALTER PUBLICATION powersync ADD TABLE ticket_external_refs;
    END IF;
END
$$;

-- What became of every alert received. Payloads are not kept, since they may contain secrets.
CREATE TABLE alert_ingest_logs (
    id UUID PRIMARY KEY,
    tenant_id UUID NOT NULL,
    integration_id UUID NOT NULL,
    fingerprint TEXT,
    outcome TEXT NOT NULL
        CHECK (outcome IN ('created', 'updated', 'repeated', 'resolved', 'ignored', 'failed')),
    ticket_id UUID,
    error TEXT,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    FOREIGN KEY (tenant_id, integration_id) REFERENCES alert_integrations (tenant_id, id),
    FOREIGN KEY (tenant_id, ticket_id) REFERENCES tickets (tenant_id, id) ON DELETE CASCADE
);

CREATE INDEX idx_alert_ingest_logs_tenant_created ON alert_ingest_logs (tenant_id, created_at DESC);
CREATE INDEX idx_alert_ingest_logs_created ON alert_ingest_logs (created_at);
