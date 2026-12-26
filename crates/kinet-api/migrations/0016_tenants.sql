-- Multi-tenancy: every business record belongs to exactly one tenant. Rows keyed by a user
-- (credentials, refresh tokens, avatars, preferences) are scoped through users.tenant_id.
CREATE TABLE tenants (
    id UUID PRIMARY KEY,
    -- Login name and DNS label; the API never changes it after creation.
    slug TEXT NOT NULL UNIQUE CHECK (length(slug) <= 63 AND slug ~ '^[a-z0-9]+(-[a-z0-9]+)*$'),
    display_name TEXT NOT NULL,
    is_active BOOLEAN NOT NULL DEFAULT TRUE,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

INSERT INTO tenants (id, slug, display_name) VALUES ('01950000-0000-7000-8000-000000000001', 'default', 'Default');

-- Existing rows move to the default tenant. The column default is dropped right away so an
-- INSERT that forgets the tenant fails instead of landing in the default one.
ALTER TABLE users ADD COLUMN tenant_id UUID DEFAULT '01950000-0000-7000-8000-000000000001' REFERENCES tenants(id);
ALTER TABLE users ALTER COLUMN tenant_id DROP DEFAULT;
ALTER TABLE tickets ADD COLUMN tenant_id UUID NOT NULL DEFAULT '01950000-0000-7000-8000-000000000001' REFERENCES tenants(id);
ALTER TABLE tickets ALTER COLUMN tenant_id DROP DEFAULT;
ALTER TABLE ticket_comments ADD COLUMN tenant_id UUID NOT NULL DEFAULT '01950000-0000-7000-8000-000000000001' REFERENCES tenants(id);
ALTER TABLE ticket_comments ALTER COLUMN tenant_id DROP DEFAULT;
ALTER TABLE ticket_links ADD COLUMN tenant_id UUID NOT NULL DEFAULT '01950000-0000-7000-8000-000000000001' REFERENCES tenants(id);
ALTER TABLE ticket_links ALTER COLUMN tenant_id DROP DEFAULT;
ALTER TABLE ticket_audit_logs ADD COLUMN tenant_id UUID NOT NULL DEFAULT '01950000-0000-7000-8000-000000000001' REFERENCES tenants(id);
ALTER TABLE ticket_audit_logs ALTER COLUMN tenant_id DROP DEFAULT;
ALTER TABLE ticket_watchers ADD COLUMN tenant_id UUID NOT NULL DEFAULT '01950000-0000-7000-8000-000000000001' REFERENCES tenants(id);
ALTER TABLE ticket_watchers ALTER COLUMN tenant_id DROP DEFAULT;
ALTER TABLE ticket_attachments ADD COLUMN tenant_id UUID NOT NULL DEFAULT '01950000-0000-7000-8000-000000000001' REFERENCES tenants(id);
ALTER TABLE ticket_attachments ALTER COLUMN tenant_id DROP DEFAULT;
ALTER TABLE attachment_upload_sessions ADD COLUMN tenant_id UUID NOT NULL DEFAULT '01950000-0000-7000-8000-000000000001' REFERENCES tenants(id);
ALTER TABLE attachment_upload_sessions ALTER COLUMN tenant_id DROP DEFAULT;
ALTER TABLE user_groups ADD COLUMN tenant_id UUID NOT NULL DEFAULT '01950000-0000-7000-8000-000000000001' REFERENCES tenants(id);
ALTER TABLE user_groups ALTER COLUMN tenant_id DROP DEFAULT;
ALTER TABLE user_group_members ADD COLUMN tenant_id UUID NOT NULL DEFAULT '01950000-0000-7000-8000-000000000001' REFERENCES tenants(id);
ALTER TABLE user_group_members ALTER COLUMN tenant_id DROP DEFAULT;
ALTER TABLE ticket_queues ADD COLUMN tenant_id UUID NOT NULL DEFAULT '01950000-0000-7000-8000-000000000001' REFERENCES tenants(id);
ALTER TABLE ticket_queues ALTER COLUMN tenant_id DROP DEFAULT;
ALTER TABLE ticket_field_definitions ADD COLUMN tenant_id UUID NOT NULL DEFAULT '01950000-0000-7000-8000-000000000001' REFERENCES tenants(id);
ALTER TABLE ticket_field_definitions ALTER COLUMN tenant_id DROP DEFAULT;
ALTER TABLE ticket_field_options ADD COLUMN tenant_id UUID NOT NULL DEFAULT '01950000-0000-7000-8000-000000000001' REFERENCES tenants(id);
ALTER TABLE ticket_field_options ALTER COLUMN tenant_id DROP DEFAULT;
ALTER TABLE schema_audit_logs ADD COLUMN tenant_id UUID NOT NULL DEFAULT '01950000-0000-7000-8000-000000000001' REFERENCES tenants(id);
ALTER TABLE schema_audit_logs ALTER COLUMN tenant_id DROP DEFAULT;
ALTER TABLE notifications ADD COLUMN tenant_id UUID NOT NULL DEFAULT '01950000-0000-7000-8000-000000000001' REFERENCES tenants(id);
ALTER TABLE notifications ALTER COLUMN tenant_id DROP DEFAULT;
ALTER TABLE notification_outbox ADD COLUMN tenant_id UUID NOT NULL DEFAULT '01950000-0000-7000-8000-000000000001' REFERENCES tenants(id);
ALTER TABLE notification_outbox ALTER COLUMN tenant_id DROP DEFAULT;

-- Platform-level super admins are the only users without a tenant.
ALTER TABLE users DROP CONSTRAINT users_role_check;
ALTER TABLE users ADD CONSTRAINT users_role_check
    CHECK (role IN ('super_admin', 'admin', 'operator', 'requester'));
ALTER TABLE users ADD CONSTRAINT users_tenant_check
    CHECK ((role = 'super_admin') = (tenant_id IS NULL));

-- Uniqueness is per tenant.
ALTER TABLE users DROP CONSTRAINT users_email_key;
ALTER TABLE users ADD CONSTRAINT users_tenant_email_key UNIQUE NULLS NOT DISTINCT (tenant_id, email);
ALTER TABLE user_groups DROP CONSTRAINT user_groups_slug_key;
ALTER TABLE user_groups ADD CONSTRAINT user_groups_tenant_slug_key UNIQUE (tenant_id, slug);
ALTER TABLE tickets DROP CONSTRAINT tickets_ticket_key_key;
ALTER TABLE tickets ADD CONSTRAINT tickets_tenant_ticket_key_key UNIQUE (tenant_id, ticket_key);
ALTER TABLE ticket_field_definitions DROP CONSTRAINT ticket_field_definitions_scope_field_key_key;
ALTER TABLE ticket_field_definitions
    ADD CONSTRAINT ticket_field_definitions_tenant_scope_field_key_key UNIQUE (tenant_id, scope, field_key);

-- Composite foreign keys make a reference into another tenant impossible.
ALTER TABLE users ADD CONSTRAINT users_tenant_id_id_key UNIQUE (tenant_id, id);
ALTER TABLE tickets ADD CONSTRAINT tickets_tenant_id_id_key UNIQUE (tenant_id, id);
ALTER TABLE user_groups ADD CONSTRAINT user_groups_tenant_id_id_key UNIQUE (tenant_id, id);
ALTER TABLE ticket_field_definitions ADD CONSTRAINT ticket_field_definitions_tenant_id_id_key UNIQUE (tenant_id, id);
ALTER TABLE tickets DROP CONSTRAINT tickets_requester_id_fkey;
ALTER TABLE tickets ADD CONSTRAINT tickets_requester_id_fkey
    FOREIGN KEY (tenant_id, requester_id) REFERENCES users (tenant_id, id);
ALTER TABLE tickets DROP CONSTRAINT tickets_assignee_id_fkey;
ALTER TABLE tickets ADD CONSTRAINT tickets_assignee_id_fkey
    FOREIGN KEY (tenant_id, assignee_id) REFERENCES users (tenant_id, id);
ALTER TABLE tickets DROP CONSTRAINT tickets_assignee_group_id_fkey;
ALTER TABLE tickets ADD CONSTRAINT tickets_assignee_group_id_fkey
    FOREIGN KEY (tenant_id, assignee_group_id) REFERENCES user_groups (tenant_id, id);
ALTER TABLE ticket_comments DROP CONSTRAINT ticket_comments_ticket_id_fkey;
ALTER TABLE ticket_comments ADD CONSTRAINT ticket_comments_ticket_id_fkey
    FOREIGN KEY (tenant_id, ticket_id) REFERENCES tickets (tenant_id, id);
ALTER TABLE ticket_comments DROP CONSTRAINT ticket_comments_author_id_fkey;
ALTER TABLE ticket_comments ADD CONSTRAINT ticket_comments_author_id_fkey
    FOREIGN KEY (tenant_id, author_id) REFERENCES users (tenant_id, id);
ALTER TABLE ticket_links DROP CONSTRAINT ticket_links_source_ticket_id_fkey;
ALTER TABLE ticket_links ADD CONSTRAINT ticket_links_source_ticket_id_fkey
    FOREIGN KEY (tenant_id, source_ticket_id) REFERENCES tickets (tenant_id, id);
ALTER TABLE ticket_links DROP CONSTRAINT ticket_links_target_ticket_id_fkey;
ALTER TABLE ticket_links ADD CONSTRAINT ticket_links_target_ticket_id_fkey
    FOREIGN KEY (tenant_id, target_ticket_id) REFERENCES tickets (tenant_id, id);
ALTER TABLE ticket_links DROP CONSTRAINT ticket_links_created_by_fkey;
ALTER TABLE ticket_links ADD CONSTRAINT ticket_links_created_by_fkey
    FOREIGN KEY (tenant_id, created_by) REFERENCES users (tenant_id, id);
ALTER TABLE ticket_audit_logs DROP CONSTRAINT ticket_audit_logs_ticket_id_fkey;
ALTER TABLE ticket_audit_logs ADD CONSTRAINT ticket_audit_logs_ticket_id_fkey
    FOREIGN KEY (tenant_id, ticket_id) REFERENCES tickets (tenant_id, id);
ALTER TABLE ticket_audit_logs DROP CONSTRAINT ticket_audit_logs_actor_id_fkey;
ALTER TABLE ticket_audit_logs ADD CONSTRAINT ticket_audit_logs_actor_id_fkey
    FOREIGN KEY (tenant_id, actor_id) REFERENCES users (tenant_id, id);
ALTER TABLE ticket_watchers DROP CONSTRAINT ticket_watchers_ticket_id_fkey;
ALTER TABLE ticket_watchers ADD CONSTRAINT ticket_watchers_ticket_id_fkey
    FOREIGN KEY (tenant_id, ticket_id) REFERENCES tickets (tenant_id, id);
ALTER TABLE ticket_watchers DROP CONSTRAINT ticket_watchers_user_id_fkey;
ALTER TABLE ticket_watchers ADD CONSTRAINT ticket_watchers_user_id_fkey
    FOREIGN KEY (tenant_id, user_id) REFERENCES users (tenant_id, id);
ALTER TABLE ticket_attachments DROP CONSTRAINT ticket_attachments_ticket_id_fkey;
ALTER TABLE ticket_attachments ADD CONSTRAINT ticket_attachments_ticket_id_fkey
    FOREIGN KEY (tenant_id, ticket_id) REFERENCES tickets (tenant_id, id);
ALTER TABLE ticket_attachments DROP CONSTRAINT ticket_attachments_uploaded_by_fkey;
ALTER TABLE ticket_attachments ADD CONSTRAINT ticket_attachments_uploaded_by_fkey
    FOREIGN KEY (tenant_id, uploaded_by) REFERENCES users (tenant_id, id);
ALTER TABLE attachment_upload_sessions DROP CONSTRAINT attachment_upload_sessions_ticket_id_fkey;
ALTER TABLE attachment_upload_sessions ADD CONSTRAINT attachment_upload_sessions_ticket_id_fkey
    FOREIGN KEY (tenant_id, ticket_id) REFERENCES tickets (tenant_id, id);
ALTER TABLE attachment_upload_sessions DROP CONSTRAINT attachment_upload_sessions_uploaded_by_fkey;
ALTER TABLE attachment_upload_sessions ADD CONSTRAINT attachment_upload_sessions_uploaded_by_fkey
    FOREIGN KEY (tenant_id, uploaded_by) REFERENCES users (tenant_id, id);
ALTER TABLE user_group_members DROP CONSTRAINT user_group_members_group_id_fkey;
ALTER TABLE user_group_members ADD CONSTRAINT user_group_members_group_id_fkey
    FOREIGN KEY (tenant_id, group_id) REFERENCES user_groups (tenant_id, id) ON DELETE CASCADE;
ALTER TABLE user_group_members DROP CONSTRAINT user_group_members_user_id_fkey;
ALTER TABLE user_group_members ADD CONSTRAINT user_group_members_user_id_fkey
    FOREIGN KEY (tenant_id, user_id) REFERENCES users (tenant_id, id) ON DELETE CASCADE;
ALTER TABLE ticket_queues DROP CONSTRAINT ticket_queues_group_id_fkey;
ALTER TABLE ticket_queues ADD CONSTRAINT ticket_queues_group_id_fkey
    FOREIGN KEY (tenant_id, group_id) REFERENCES user_groups (tenant_id, id) ON DELETE CASCADE;
ALTER TABLE ticket_field_options DROP CONSTRAINT ticket_field_options_field_definition_id_fkey;
ALTER TABLE ticket_field_options ADD CONSTRAINT ticket_field_options_field_definition_id_fkey
    FOREIGN KEY (tenant_id, field_definition_id) REFERENCES ticket_field_definitions (tenant_id, id) ON DELETE CASCADE;
ALTER TABLE schema_audit_logs DROP CONSTRAINT schema_audit_logs_actor_id_fkey;
ALTER TABLE schema_audit_logs ADD CONSTRAINT schema_audit_logs_actor_id_fkey
    FOREIGN KEY (tenant_id, actor_id) REFERENCES users (tenant_id, id);
ALTER TABLE notifications DROP CONSTRAINT notifications_user_id_fkey;
ALTER TABLE notifications ADD CONSTRAINT notifications_user_id_fkey
    FOREIGN KEY (tenant_id, user_id) REFERENCES users (tenant_id, id) ON DELETE CASCADE;
ALTER TABLE notifications DROP CONSTRAINT notifications_ticket_id_fkey;
ALTER TABLE notifications ADD CONSTRAINT notifications_ticket_id_fkey
    FOREIGN KEY (tenant_id, ticket_id) REFERENCES tickets (tenant_id, id) ON DELETE CASCADE;
ALTER TABLE notifications DROP CONSTRAINT notifications_actor_id_fkey;
ALTER TABLE notifications ADD CONSTRAINT notifications_actor_id_fkey
    FOREIGN KEY (tenant_id, actor_id) REFERENCES users (tenant_id, id) ON DELETE SET NULL (actor_id);
ALTER TABLE notification_outbox DROP CONSTRAINT notification_outbox_ticket_id_fkey;
ALTER TABLE notification_outbox ADD CONSTRAINT notification_outbox_ticket_id_fkey
    FOREIGN KEY (tenant_id, ticket_id) REFERENCES tickets (tenant_id, id) ON DELETE SET NULL (ticket_id);
ALTER TABLE notification_outbox DROP CONSTRAINT notification_outbox_recipient_user_id_fkey;
ALTER TABLE notification_outbox ADD CONSTRAINT notification_outbox_recipient_user_id_fkey
    FOREIGN KEY (tenant_id, recipient_user_id) REFERENCES users (tenant_id, id) ON DELETE SET NULL (recipient_user_id);

CREATE INDEX idx_tickets_tenant_active_updated ON tickets (tenant_id, is_archived, updated_at DESC);
CREATE INDEX idx_users_tenant_created ON users (tenant_id, created_at DESC, id DESC);

-- Ticket numbers count per tenant and type; the default tenant continues its old sequences.
CREATE TABLE ticket_counters (
    tenant_id UUID NOT NULL REFERENCES tenants(id),
    ticket_type TEXT NOT NULL,
    last_number BIGINT NOT NULL,
    PRIMARY KEY (tenant_id, ticket_type)
);

DO $$
DECLARE
    kind TEXT;
BEGIN
    FOREACH kind IN ARRAY ARRAY['incident', 'change_request', 'inquiry', 'problem', 'release', 'request'] LOOP
        EXECUTE format(
            'INSERT INTO ticket_counters (tenant_id, ticket_type, last_number)
             SELECT %L, %L, CASE WHEN is_called THEN last_value ELSE last_value - 1 END FROM %I',
            '01950000-0000-7000-8000-000000000001', kind, 'ticket_seq_' || kind
        );
        EXECUTE format('DROP SEQUENCE %I', 'ticket_seq_' || kind);
    END LOOP;
END
$$;

-- Creates the built-in priority, status, and detail fields of a new tenant.
CREATE FUNCTION seed_tenant_ticket_fields(p_tenant_id UUID) RETURNS VOID LANGUAGE sql AS $$
    INSERT INTO ticket_field_definitions (
        id, tenant_id, field_key, label, scope, field_kind, storage_kind, is_system,
        is_required, default_value, placeholder, display_order, requester_visible, is_active
    )
    SELECT gen_random_uuid(), p_tenant_id, v.* FROM (VALUES
        -- Global Priority (system)
        ('priority', 'Priority', 'global', 'select', 'priority', TRUE, TRUE, '"medium"'::jsonb, NULL, 0, TRUE, TRUE),

        -- Per-type Statuses (system)
        ('status', 'Status', 'incident', 'select', 'status', TRUE, TRUE, NULL, NULL, 0, FALSE, TRUE),
        ('status', 'Status', 'change_request', 'select', 'status', TRUE, TRUE, NULL, NULL, 0, FALSE, TRUE),
        ('status', 'Status', 'inquiry', 'select', 'status', TRUE, TRUE, NULL, NULL, 0, TRUE, TRUE),
        ('status', 'Status', 'problem', 'select', 'status', TRUE, TRUE, NULL, NULL, 0, FALSE, TRUE),
        ('status', 'Status', 'release', 'select', 'status', TRUE, TRUE, NULL, NULL, 0, FALSE, TRUE),
        ('status', 'Status', 'request', 'select', 'status', TRUE, TRUE, NULL, NULL, 0, TRUE, TRUE),

        -- Incident detail fields (6)
        ('severity', 'Severity', 'incident', 'select', 'detail', FALSE, FALSE, NULL, NULL, 1, FALSE, TRUE),
        ('impact', 'Impact', 'incident', 'text', 'detail', FALSE, FALSE, NULL, 'Affected customer workflows or scope', 2, FALSE, TRUE),
        ('affected_service', 'Affected Service', 'incident', 'text', 'detail', FALSE, FALSE, NULL, 'e.g. checkout-api', 3, FALSE, TRUE),
        ('detected_at', 'Detected At', 'incident', 'datetime', 'detail', FALSE, FALSE, NULL, '2026-12-05T09:00:00Z', 4, FALSE, TRUE),
        ('mitigated_at', 'Mitigated At', 'incident', 'datetime', 'detail', FALSE, FALSE, NULL, '2026-12-05T09:30:00Z', 5, FALSE, TRUE),
        ('resolved_at', 'Resolved At', 'incident', 'datetime', 'detail', FALSE, FALSE, NULL, '2026-12-05T10:00:00Z', 6, FALSE, TRUE),

        -- Change Request detail fields (5)
        ('change_type', 'Change Type', 'change_request', 'select', 'detail', FALSE, FALSE, NULL, NULL, 1, FALSE, TRUE),
        ('risk_level', 'Risk Level', 'change_request', 'select', 'detail', FALSE, FALSE, NULL, NULL, 2, FALSE, TRUE),
        ('planned_start_at', 'Planned Start At', 'change_request', 'datetime', 'detail', FALSE, FALSE, NULL, '2026-12-06T01:00:00Z', 3, FALSE, TRUE),
        ('planned_end_at', 'Planned End At', 'change_request', 'datetime', 'detail', FALSE, FALSE, NULL, '2026-12-06T02:00:00Z', 4, FALSE, TRUE),
        ('rollback_plan', 'Rollback Plan', 'change_request', 'textarea', 'detail', FALSE, FALSE, NULL, 'Steps to safely revert if verification fails', 5, FALSE, TRUE),

        -- Inquiry detail fields (2)
        ('category', 'Category', 'inquiry', 'text', 'detail', FALSE, FALSE, NULL, 'e.g. billing, access, vpn', 1, TRUE, TRUE),
        ('channel', 'Channel', 'inquiry', 'select', 'detail', FALSE, FALSE, NULL, NULL, 2, TRUE, TRUE),

        -- Problem detail fields (3)
        ('affected_service', 'Affected Service', 'problem', 'text', 'detail', FALSE, FALSE, NULL, 'e.g. auth-api', 1, FALSE, TRUE),
        ('root_cause', 'Root Cause', 'problem', 'textarea', 'detail', FALSE, FALSE, NULL, 'Confirmed underlying cause', 2, FALSE, TRUE),
        ('workaround', 'Workaround', 'problem', 'textarea', 'detail', FALSE, FALSE, NULL, 'Temporary mitigation for operators', 3, FALSE, TRUE),

        -- Release detail fields (5)
        ('version_tag', 'Version Tag', 'release', 'text', 'detail', FALSE, FALSE, NULL, 'e.g. v1.4.2', 1, FALSE, TRUE),
        ('environment', 'Environment', 'release', 'text', 'detail', FALSE, FALSE, NULL, 'e.g. production', 2, FALSE, TRUE),
        ('planned_release_at', 'Planned Release At', 'release', 'datetime', 'detail', FALSE, FALSE, NULL, '2026-12-07T10:00:00Z', 3, FALSE, TRUE),
        ('released_at', 'Released At', 'release', 'datetime', 'detail', FALSE, FALSE, NULL, '2026-12-07T10:15:00Z', 4, FALSE, TRUE),
        ('release_notes', 'Release Notes', 'release', 'textarea', 'detail', FALSE, FALSE, NULL, 'Summary of included changes and verification notes', 5, FALSE, TRUE),

        -- Request detail fields (3)
        ('request_category', 'Request Category', 'request', 'text', 'detail', FALSE, FALSE, NULL, 'e.g. access, hardware, account', 1, TRUE, TRUE),
        ('target_system', 'Target System', 'request', 'text', 'detail', FALSE, FALSE, NULL, 'e.g. github, okta, aws', 2, TRUE, TRUE),
        ('requested_due_at', 'Requested Due At', 'request', 'datetime', 'detail', FALSE, FALSE, NULL, '2026-12-10', 3, TRUE, TRUE)
    ) AS v;

    INSERT INTO ticket_field_options (
        id, tenant_id, field_definition_id, option_key, label, description, display_order,
        is_active, is_closed, is_initial, is_reopen_target
    )
    SELECT gen_random_uuid(), p_tenant_id, f.id, v.option_key, v.label, v.description,
           v.display_order, v.is_active, v.is_closed, v.is_initial, v.is_reopen_target
    FROM (VALUES
        -- Priority options
        ('global', 'priority', 'urgent', 'Urgent', 'Critical production outage or severe security/business impact requiring immediate action.', 0, TRUE, FALSE, FALSE, FALSE),
        ('global', 'priority', 'high', 'High', 'Major degradation or time-sensitive issue affecting multiple users or key workflows.', 1, TRUE, FALSE, FALSE, FALSE),
        ('global', 'priority', 'medium', 'Medium', 'Standard operational issue or request with moderate impact or workaround.', 2, TRUE, FALSE, FALSE, FALSE),
        ('global', 'priority', 'low', 'Low', 'Minor inconvenience, cosmetic issue, or non-urgent informational inquiry.', 3, TRUE, FALSE, FALSE, FALSE),

        -- Incident statuses
        ('incident', 'status', 'new', 'New', NULL, 0, TRUE, FALSE, TRUE, FALSE),
        ('incident', 'status', 'triaged', 'Triaged', NULL, 1, TRUE, FALSE, FALSE, FALSE),
        ('incident', 'status', 'in_progress', 'In Progress', NULL, 2, TRUE, FALSE, FALSE, TRUE),
        ('incident', 'status', 'mitigated', 'Mitigated', NULL, 3, TRUE, FALSE, FALSE, FALSE),
        ('incident', 'status', 'resolved', 'Resolved', NULL, 4, TRUE, FALSE, FALSE, FALSE),
        ('incident', 'status', 'closed', 'Closed', NULL, 5, TRUE, TRUE, FALSE, FALSE),
        ('incident', 'status', 'cancelled', 'Cancelled', NULL, 6, TRUE, TRUE, FALSE, FALSE),

        -- Change Request statuses
        ('change_request', 'status', 'draft', 'Draft', NULL, 0, TRUE, FALSE, TRUE, TRUE),
        ('change_request', 'status', 'submitted', 'Submitted', NULL, 1, TRUE, FALSE, FALSE, FALSE),
        ('change_request', 'status', 'scheduled', 'Scheduled', NULL, 2, TRUE, FALSE, FALSE, FALSE),
        ('change_request', 'status', 'in_progress', 'In Progress', NULL, 3, TRUE, FALSE, FALSE, FALSE),
        ('change_request', 'status', 'completed', 'Completed', NULL, 4, TRUE, FALSE, FALSE, FALSE),
        ('change_request', 'status', 'closed', 'Closed', NULL, 5, TRUE, TRUE, FALSE, FALSE),
        ('change_request', 'status', 'rolled_back', 'Rolled Back', NULL, 6, TRUE, TRUE, FALSE, FALSE),
        ('change_request', 'status', 'cancelled', 'Cancelled', NULL, 7, TRUE, TRUE, FALSE, FALSE),

        -- Inquiry statuses
        ('inquiry', 'status', 'new', 'New', NULL, 0, TRUE, FALSE, TRUE, FALSE),
        ('inquiry', 'status', 'in_progress', 'In Progress', NULL, 1, TRUE, FALSE, FALSE, TRUE),
        ('inquiry', 'status', 'waiting_on_requester', 'Waiting On Requester', NULL, 2, TRUE, FALSE, FALSE, FALSE),
        ('inquiry', 'status', 'answered', 'Answered', NULL, 3, TRUE, FALSE, FALSE, FALSE),
        ('inquiry', 'status', 'closed', 'Closed', NULL, 4, TRUE, TRUE, FALSE, FALSE),
        ('inquiry', 'status', 'cancelled', 'Cancelled', NULL, 5, TRUE, TRUE, FALSE, FALSE),

        -- Problem statuses
        ('problem', 'status', 'new', 'New', NULL, 0, TRUE, FALSE, TRUE, FALSE),
        ('problem', 'status', 'investigating', 'Investigating', NULL, 1, TRUE, FALSE, FALSE, TRUE),
        ('problem', 'status', 'root_cause_identified', 'Root Cause Identified', NULL, 2, TRUE, FALSE, FALSE, FALSE),
        ('problem', 'status', 'known_error', 'Known Error', NULL, 3, TRUE, FALSE, FALSE, FALSE),
        ('problem', 'status', 'resolved', 'Resolved', NULL, 4, TRUE, FALSE, FALSE, FALSE),
        ('problem', 'status', 'closed', 'Closed', NULL, 5, TRUE, TRUE, FALSE, FALSE),
        ('problem', 'status', 'cancelled', 'Cancelled', NULL, 6, TRUE, TRUE, FALSE, FALSE),

        -- Release statuses
        ('release', 'status', 'planned', 'Planned', NULL, 0, TRUE, FALSE, TRUE, TRUE),
        ('release', 'status', 'building', 'Building', NULL, 1, TRUE, FALSE, FALSE, FALSE),
        ('release', 'status', 'ready', 'Ready', NULL, 2, TRUE, FALSE, FALSE, FALSE),
        ('release', 'status', 'deploying', 'Deploying', NULL, 3, TRUE, FALSE, FALSE, FALSE),
        ('release', 'status', 'deployed', 'Deployed', NULL, 4, TRUE, FALSE, FALSE, FALSE),
        ('release', 'status', 'closed', 'Closed', NULL, 5, TRUE, TRUE, FALSE, FALSE),
        ('release', 'status', 'rolled_back', 'Rolled Back', NULL, 6, TRUE, TRUE, FALSE, FALSE),
        ('release', 'status', 'cancelled', 'Cancelled', NULL, 7, TRUE, TRUE, FALSE, FALSE),

        -- Request statuses
        ('request', 'status', 'new', 'New', NULL, 0, TRUE, FALSE, TRUE, FALSE),
        ('request', 'status', 'triaged', 'Triaged', NULL, 1, TRUE, FALSE, FALSE, FALSE),
        ('request', 'status', 'in_progress', 'In Progress', NULL, 2, TRUE, FALSE, FALSE, TRUE),
        ('request', 'status', 'waiting_on_requester', 'Waiting On Requester', NULL, 3, TRUE, FALSE, FALSE, FALSE),
        ('request', 'status', 'fulfilled', 'Fulfilled', NULL, 4, TRUE, FALSE, FALSE, FALSE),
        ('request', 'status', 'closed', 'Closed', NULL, 5, TRUE, TRUE, FALSE, FALSE),
        ('request', 'status', 'rejected', 'Rejected', NULL, 6, TRUE, TRUE, FALSE, FALSE),
        ('request', 'status', 'cancelled', 'Cancelled', NULL, 7, TRUE, TRUE, FALSE, FALSE),

        -- Incident severity options
        ('incident', 'severity', 'sev1', 'Sev1', 'Critical outage affecting all users or core revenue/security systems with no workaround.', 0, TRUE, FALSE, FALSE, FALSE),
        ('incident', 'severity', 'sev2', 'Sev2', 'Major service degradation or partial outage impacting significant workflows.', 1, TRUE, FALSE, FALSE, FALSE),
        ('incident', 'severity', 'sev3', 'Sev3', 'Moderate impact affecting a subset of users or non-critical workflow with a workaround.', 2, TRUE, FALSE, FALSE, FALSE),
        ('incident', 'severity', 'sev4', 'Sev4', 'Minor issue or localized glitch with minimal operational impact.', 3, TRUE, FALSE, FALSE, FALSE),

        -- Change Request change_type options
        ('change_request', 'change_type', 'standard', 'Standard', 'Pre-approved, low-risk, repeatable routine change following an established procedure.', 0, TRUE, FALSE, FALSE, FALSE),
        ('change_request', 'change_type', 'normal', 'Normal', 'Non-routine change requiring standard impact review, testing, and approval before execution.', 1, TRUE, FALSE, FALSE, FALSE),
        ('change_request', 'change_type', 'emergency', 'Emergency', 'Urgent change required immediately to resolve or prevent a critical incident or security risk.', 2, TRUE, FALSE, FALSE, FALSE),

        -- Change Request risk_level options
        ('change_request', 'risk_level', 'low', 'Low', 'Minimal risk of service disruption; isolated scope and straightforward rollback.', 0, TRUE, FALSE, FALSE, FALSE),
        ('change_request', 'risk_level', 'medium', 'Medium', 'Moderate risk; affects shared components or requires coordinated deployment and rollback.', 1, TRUE, FALSE, FALSE, FALSE),
        ('change_request', 'risk_level', 'high', 'High', 'High risk of widespread disruption, data impact, or complex rollback.', 2, TRUE, FALSE, FALSE, FALSE),

        -- Inquiry channel options
        ('inquiry', 'channel', 'portal', 'Portal', 'Submitted or tracked through the self-service web portal.', 0, TRUE, FALSE, FALSE, FALSE),
        ('inquiry', 'channel', 'email', 'Email', 'Received via email correspondence or mail support queue.', 1, TRUE, FALSE, FALSE, FALSE),
        ('inquiry', 'channel', 'chat', 'Chat', 'Originated from real-time messaging or live chat support.', 2, TRUE, FALSE, FALSE, FALSE),
        ('inquiry', 'channel', 'phone', 'Phone', 'Originated from a telephone call or voice support interaction.', 3, TRUE, FALSE, FALSE, FALSE)
    ) AS v (scope, field_key, option_key, label, description, display_order,
            is_active, is_closed, is_initial, is_reopen_target)
    JOIN ticket_field_definitions f
      ON f.tenant_id = p_tenant_id AND f.scope = v.scope AND f.field_key = v.field_key;
$$;

-- Audit trail of super admins acting as tenant users.
CREATE TABLE impersonation_events (
    id UUID PRIMARY KEY,
    impersonator_id UUID NOT NULL REFERENCES users(id),
    target_user_id UUID NOT NULL REFERENCES users(id),
    started_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    ended_at TIMESTAMPTZ
);

CREATE INDEX idx_impersonation_events_started ON impersonation_events (started_at DESC, id DESC);
CREATE INDEX idx_impersonation_events_open ON impersonation_events (impersonator_id) WHERE ended_at IS NULL;
