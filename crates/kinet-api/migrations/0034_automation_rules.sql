-- Rules that change tickets by themselves: when `trigger_type` happens and `conditions` match, then
-- `actions`. The API validates both lists.
CREATE TABLE automation_rules (
    id UUID PRIMARY KEY,
    tenant_id UUID NOT NULL REFERENCES tenants (id),
    name TEXT NOT NULL,
    description TEXT NOT NULL DEFAULT '',
    enabled BOOLEAN NOT NULL,
    execution_order INTEGER NOT NULL,
    trigger_type TEXT NOT NULL CHECK (trigger_type IN (
        'ticket_created', 'ticket_updated', 'status_changed', 'comment_added', 'link_added')),
    conditions JSONB NOT NULL,
    actions JSONB NOT NULL,
    created_by UUID NOT NULL,
    updated_by UUID NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    UNIQUE (tenant_id, id),
    FOREIGN KEY (tenant_id, created_by) REFERENCES users (tenant_id, id),
    FOREIGN KEY (tenant_id, updated_by) REFERENCES users (tenant_id, id)
);

CREATE INDEX idx_automation_rules_order ON automation_rules (tenant_id, execution_order);

-- The rule that made a change. The name stays when the rule is deleted.
ALTER TABLE ticket_audit_logs
    ADD COLUMN automation_rule_id UUID,
    ADD COLUMN automation_rule_name TEXT,
    ADD CONSTRAINT ticket_audit_logs_automation_rule_fkey
        FOREIGN KEY (tenant_id, automation_rule_id) REFERENCES automation_rules (tenant_id, id)
        ON DELETE SET NULL (automation_rule_id);
CREATE INDEX idx_ticket_audit_logs_automation_rule
    ON ticket_audit_logs (automation_rule_id) WHERE automation_rule_id IS NOT NULL;
ALTER TABLE ticket_audit_logs ADD CONSTRAINT ticket_audit_logs_tenant_id_id_key UNIQUE (tenant_id, id);

-- Changes that rules have not looked at yet. Rows are deleted once they have.
CREATE TABLE automation_events (
    id BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    tenant_id UUID NOT NULL,
    audit_log_id UUID NOT NULL,
    -- The change by a person or an integration that the rules reacted to in the first place, as the
    -- ID of its audit log entry, and how many rules lie in between.
    cascade_id UUID NOT NULL,
    depth INTEGER NOT NULL,
    attempts INTEGER NOT NULL DEFAULT 0,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    FOREIGN KEY (tenant_id, audit_log_id) REFERENCES ticket_audit_logs (tenant_id, id)
        ON DELETE CASCADE
);

CREATE INDEX idx_automation_events_queue ON automation_events (attempts, id);

CREATE TABLE automation_executions (
    id UUID PRIMARY KEY,
    tenant_id UUID NOT NULL,
    rule_id UUID NOT NULL,
    ticket_id UUID NOT NULL,
    trigger_event TEXT NOT NULL,
    cascade_id UUID NOT NULL,
    status TEXT NOT NULL CHECK (status IN ('matched', 'skipped', 'failed')),
    actions_applied JSONB NOT NULL,
    error_message TEXT,
    executed_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    FOREIGN KEY (tenant_id, rule_id) REFERENCES automation_rules (tenant_id, id) ON DELETE CASCADE,
    FOREIGN KEY (tenant_id, ticket_id) REFERENCES tickets (tenant_id, id) ON DELETE CASCADE
);

CREATE INDEX idx_automation_executions_tenant ON automation_executions (tenant_id, executed_at DESC);
CREATE INDEX idx_automation_executions_rule ON automation_executions (rule_id, executed_at DESC);
CREATE INDEX idx_automation_executions_cascade ON automation_executions (cascade_id, rule_id);
CREATE INDEX idx_automation_executions_executed ON automation_executions (executed_at);
