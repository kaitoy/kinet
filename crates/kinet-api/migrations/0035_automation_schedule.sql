-- Rules for tickets that stay in a status (which a condition names) for `idle_hours`.
ALTER TABLE automation_rules DROP CONSTRAINT automation_rules_trigger_type_check;
ALTER TABLE automation_rules ADD CONSTRAINT automation_rules_trigger_type_check
    CHECK (trigger_type IN ('ticket_created', 'ticket_updated', 'status_changed', 'comment_added',
                            'link_added', 'status_idle'));
ALTER TABLE automation_rules
    ADD COLUMN idle_hours INTEGER,
    ADD CONSTRAINT automation_rules_idle_hours_check
        CHECK ((trigger_type = 'status_idle') = (idle_hours IS NOT NULL) AND idle_hours >= 1);

-- When a `status_idle` rule last ran on a ticket, so that it runs once until the ticket moves again.
-- Unlike the execution log, this is kept for as long as the rule and the ticket exist.
CREATE TABLE automation_idle_runs (
    rule_id UUID NOT NULL,
    ticket_id UUID NOT NULL,
    tenant_id UUID NOT NULL,
    -- Whether the rule did anything. If not, it tries again once it is saved.
    acted BOOLEAN NOT NULL,
    ran_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    PRIMARY KEY (rule_id, ticket_id),
    FOREIGN KEY (tenant_id, rule_id) REFERENCES automation_rules (tenant_id, id) ON DELETE CASCADE,
    FOREIGN KEY (tenant_id, ticket_id) REFERENCES tickets (tenant_id, id) ON DELETE CASCADE
);

CREATE INDEX idx_automation_idle_runs_ticket ON automation_idle_runs (ticket_id);

-- Notifications that rules send.
DO $$
DECLARE
    tbl TEXT;
BEGIN
    FOREACH tbl IN ARRAY ARRAY['notifications', 'user_notification_preferences', 'notification_outbox'] LOOP
        EXECUTE format('ALTER TABLE %I DROP CONSTRAINT %I', tbl, tbl || '_notification_type_check');
        EXECUTE format(
            'ALTER TABLE %I ADD CONSTRAINT %I CHECK (notification_type IN (
                 ''ticket_created'', ''ticket_assigned'', ''ticket_group_assigned'',
                 ''ticket_status_changed'', ''public_comment_added'', ''internal_comment_added'',
                 ''priority_escalated'', ''approval_requested'', ''approval_decided'',
                 ''automation_alert''))',
            tbl, tbl || '_notification_type_check'
        );
    END LOOP;
END
$$;
