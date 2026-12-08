ALTER TABLE tickets DROP CONSTRAINT IF EXISTS tickets_priority_check;

CREATE TABLE ticket_field_definitions (
    id UUID PRIMARY KEY,
    field_key TEXT NOT NULL,
    label TEXT NOT NULL,
    scope TEXT NOT NULL CHECK (scope IN ('global', 'incident', 'change_request', 'inquiry', 'problem', 'release', 'request')),
    field_kind TEXT NOT NULL CHECK (field_kind IN ('text', 'textarea', 'select', 'multi_select', 'number', 'datetime', 'boolean')),
    storage_kind TEXT NOT NULL DEFAULT 'detail' CHECK (storage_kind IN ('status', 'priority', 'detail')),
    is_system BOOLEAN NOT NULL DEFAULT FALSE,
    is_required BOOLEAN NOT NULL DEFAULT FALSE,
    default_value JSONB,
    placeholder TEXT,
    display_order INTEGER NOT NULL DEFAULT 0,
    requester_visible BOOLEAN NOT NULL DEFAULT FALSE,
    is_active BOOLEAN NOT NULL DEFAULT TRUE,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    UNIQUE (scope, field_key),
    CONSTRAINT ticket_field_definitions_storage_check CHECK (
        (storage_kind = 'priority' AND scope = 'global' AND field_key = 'priority' AND field_kind = 'select' AND is_system = TRUE)
        OR (storage_kind = 'status' AND scope <> 'global' AND field_key = 'status' AND field_kind = 'select' AND is_system = TRUE)
        OR (storage_kind = 'detail')
    )
);

CREATE INDEX idx_ticket_field_definitions_scope_order
    ON ticket_field_definitions (scope, display_order ASC, id ASC);
CREATE INDEX idx_ticket_field_definitions_active
    ON ticket_field_definitions (is_active);

CREATE TABLE ticket_field_options (
    id UUID PRIMARY KEY,
    field_definition_id UUID NOT NULL REFERENCES ticket_field_definitions(id) ON DELETE CASCADE,
    option_key TEXT NOT NULL,
    label TEXT NOT NULL,
    description TEXT,
    display_order INTEGER NOT NULL DEFAULT 0,
    is_active BOOLEAN NOT NULL DEFAULT TRUE,
    is_closed BOOLEAN NOT NULL DEFAULT FALSE,
    is_initial BOOLEAN NOT NULL DEFAULT FALSE,
    is_reopen_target BOOLEAN NOT NULL DEFAULT FALSE,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    UNIQUE (field_definition_id, option_key),
    CONSTRAINT ticket_field_options_closed_initial_check CHECK (NOT (is_closed AND is_initial)),
    CONSTRAINT ticket_field_options_closed_reopen_check CHECK (NOT (is_closed AND is_reopen_target)),
    CONSTRAINT ticket_field_options_initial_active_check CHECK (NOT (is_initial AND NOT is_active)),
    CONSTRAINT ticket_field_options_reopen_active_check CHECK (NOT (is_reopen_target AND NOT is_active))
);

CREATE UNIQUE INDEX uq_ticket_field_options_initial
    ON ticket_field_options (field_definition_id)
    WHERE is_initial = TRUE;
CREATE UNIQUE INDEX uq_ticket_field_options_reopen_target
    ON ticket_field_options (field_definition_id)
    WHERE is_reopen_target = TRUE;
CREATE INDEX idx_ticket_field_options_field_order
    ON ticket_field_options (field_definition_id, display_order ASC, id ASC);

CREATE TABLE schema_audit_logs (
    id UUID PRIMARY KEY,
    actor_id UUID NOT NULL REFERENCES users(id),
    entity_type TEXT NOT NULL CHECK (entity_type IN ('field_definition', 'field_option')),
    entity_id UUID NOT NULL,
    action TEXT NOT NULL,
    diffs JSONB NOT NULL,
    request_id TEXT,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX idx_schema_audit_logs_created
    ON schema_audit_logs (created_at DESC, id DESC);
CREATE INDEX idx_schema_audit_logs_entity
    ON schema_audit_logs (entity_type, entity_id);

-- ============================================================================
-- Seed built-in Priority, per-type Statuses, and 24 default detail fields
-- ============================================================================

INSERT INTO ticket_field_definitions (
    id, field_key, label, scope, field_kind, storage_kind, is_system,
    is_required, default_value, placeholder, display_order, requester_visible, is_active
) VALUES
    -- Global Priority (system)
    ('01950000-0000-7000-8000-000000010001', 'priority', 'Priority', 'global', 'select', 'priority', TRUE, TRUE, '"medium"'::jsonb, NULL, 0, TRUE, TRUE),

    -- Per-type Statuses (system)
    ('01950000-0000-7000-8000-000000010101', 'status', 'Status', 'incident', 'select', 'status', TRUE, TRUE, NULL, NULL, 0, FALSE, TRUE),
    ('01950000-0000-7000-8000-000000010201', 'status', 'Status', 'change_request', 'select', 'status', TRUE, TRUE, NULL, NULL, 0, FALSE, TRUE),
    ('01950000-0000-7000-8000-000000010301', 'status', 'Status', 'inquiry', 'select', 'status', TRUE, TRUE, NULL, NULL, 0, TRUE, TRUE),
    ('01950000-0000-7000-8000-000000010401', 'status', 'Status', 'problem', 'select', 'status', TRUE, TRUE, NULL, NULL, 0, FALSE, TRUE),
    ('01950000-0000-7000-8000-000000010501', 'status', 'Status', 'release', 'select', 'status', TRUE, TRUE, NULL, NULL, 0, FALSE, TRUE),
    ('01950000-0000-7000-8000-000000010601', 'status', 'Status', 'request', 'select', 'status', TRUE, TRUE, NULL, NULL, 0, TRUE, TRUE),

    -- Incident detail fields (6)
    ('01950000-0000-7000-8000-000000011101', 'severity', 'Severity', 'incident', 'select', 'detail', FALSE, FALSE, NULL, NULL, 1, FALSE, TRUE),
    ('01950000-0000-7000-8000-000000011102', 'impact', 'Impact', 'incident', 'text', 'detail', FALSE, FALSE, NULL, 'Affected customer workflows or scope', 2, FALSE, TRUE),
    ('01950000-0000-7000-8000-000000011103', 'affected_service', 'Affected Service', 'incident', 'text', 'detail', FALSE, FALSE, NULL, 'e.g. checkout-api', 3, FALSE, TRUE),
    ('01950000-0000-7000-8000-000000011104', 'detected_at', 'Detected At', 'incident', 'datetime', 'detail', FALSE, FALSE, NULL, '2026-12-05T09:00:00Z', 4, FALSE, TRUE),
    ('01950000-0000-7000-8000-000000011105', 'mitigated_at', 'Mitigated At', 'incident', 'datetime', 'detail', FALSE, FALSE, NULL, '2026-12-05T09:30:00Z', 5, FALSE, TRUE),
    ('01950000-0000-7000-8000-000000011106', 'resolved_at', 'Resolved At', 'incident', 'datetime', 'detail', FALSE, FALSE, NULL, '2026-12-05T10:00:00Z', 6, FALSE, TRUE),

    -- Change Request detail fields (5)
    ('01950000-0000-7000-8000-000000011201', 'change_type', 'Change Type', 'change_request', 'select', 'detail', FALSE, FALSE, NULL, NULL, 1, FALSE, TRUE),
    ('01950000-0000-7000-8000-000000011202', 'risk_level', 'Risk Level', 'change_request', 'select', 'detail', FALSE, FALSE, NULL, NULL, 2, FALSE, TRUE),
    ('01950000-0000-7000-8000-000000011203', 'planned_start_at', 'Planned Start At', 'change_request', 'datetime', 'detail', FALSE, FALSE, NULL, '2026-12-06T01:00:00Z', 3, FALSE, TRUE),
    ('01950000-0000-7000-8000-000000011204', 'planned_end_at', 'Planned End At', 'change_request', 'datetime', 'detail', FALSE, FALSE, NULL, '2026-12-06T02:00:00Z', 4, FALSE, TRUE),
    ('01950000-0000-7000-8000-000000011205', 'rollback_plan', 'Rollback Plan', 'change_request', 'textarea', 'detail', FALSE, FALSE, NULL, 'Steps to safely revert if verification fails', 5, FALSE, TRUE),

    -- Inquiry detail fields (2)
    ('01950000-0000-7000-8000-000000011301', 'category', 'Category', 'inquiry', 'text', 'detail', FALSE, FALSE, NULL, 'e.g. billing, access, vpn', 1, TRUE, TRUE),
    ('01950000-0000-7000-8000-000000011302', 'channel', 'Channel', 'inquiry', 'select', 'detail', FALSE, FALSE, NULL, NULL, 2, TRUE, TRUE),

    -- Problem detail fields (3)
    ('01950000-0000-7000-8000-000000011401', 'affected_service', 'Affected Service', 'problem', 'text', 'detail', FALSE, FALSE, NULL, 'e.g. auth-api', 1, FALSE, TRUE),
    ('01950000-0000-7000-8000-000000011402', 'root_cause', 'Root Cause', 'problem', 'textarea', 'detail', FALSE, FALSE, NULL, 'Confirmed underlying cause', 2, FALSE, TRUE),
    ('01950000-0000-7000-8000-000000011403', 'workaround', 'Workaround', 'problem', 'textarea', 'detail', FALSE, FALSE, NULL, 'Temporary mitigation for operators', 3, FALSE, TRUE),

    -- Release detail fields (5)
    ('01950000-0000-7000-8000-000000011501', 'version_tag', 'Version Tag', 'release', 'text', 'detail', FALSE, FALSE, NULL, 'e.g. v1.4.2', 1, FALSE, TRUE),
    ('01950000-0000-7000-8000-000000011502', 'environment', 'Environment', 'release', 'text', 'detail', FALSE, FALSE, NULL, 'e.g. production', 2, FALSE, TRUE),
    ('01950000-0000-7000-8000-000000011503', 'planned_release_at', 'Planned Release At', 'release', 'datetime', 'detail', FALSE, FALSE, NULL, '2026-12-07T10:00:00Z', 3, FALSE, TRUE),
    ('01950000-0000-7000-8000-000000011504', 'released_at', 'Released At', 'release', 'datetime', 'detail', FALSE, FALSE, NULL, '2026-12-07T10:15:00Z', 4, FALSE, TRUE),
    ('01950000-0000-7000-8000-000000011505', 'release_notes', 'Release Notes', 'release', 'textarea', 'detail', FALSE, FALSE, NULL, 'Summary of included changes and verification notes', 5, FALSE, TRUE),

    -- Request detail fields (3)
    ('01950000-0000-7000-8000-000000011601', 'request_category', 'Request Category', 'request', 'text', 'detail', FALSE, FALSE, NULL, 'e.g. access, hardware, account', 1, TRUE, TRUE),
    ('01950000-0000-7000-8000-000000011602', 'target_system', 'Target System', 'request', 'text', 'detail', FALSE, FALSE, NULL, 'e.g. github, okta, aws', 2, TRUE, TRUE),
    ('01950000-0000-7000-8000-000000011603', 'requested_due_at', 'Requested Due At', 'request', 'datetime', 'detail', FALSE, FALSE, NULL, '2026-12-10', 3, TRUE, TRUE);

INSERT INTO ticket_field_options (
    id, field_definition_id, option_key, label, description, display_order,
    is_active, is_closed, is_initial, is_reopen_target
) VALUES
    -- Priority options
    ('01950000-0000-7000-8000-000000020001', '01950000-0000-7000-8000-000000010001', 'urgent', 'Urgent', 'Critical production outage or severe security/business impact requiring immediate action.', 0, TRUE, FALSE, FALSE, FALSE),
    ('01950000-0000-7000-8000-000000020002', '01950000-0000-7000-8000-000000010001', 'high', 'High', 'Major degradation or time-sensitive issue affecting multiple users or key workflows.', 1, TRUE, FALSE, FALSE, FALSE),
    ('01950000-0000-7000-8000-000000020003', '01950000-0000-7000-8000-000000010001', 'medium', 'Medium', 'Standard operational issue or request with moderate impact or workaround.', 2, TRUE, FALSE, FALSE, FALSE),
    ('01950000-0000-7000-8000-000000020004', '01950000-0000-7000-8000-000000010001', 'low', 'Low', 'Minor inconvenience, cosmetic issue, or non-urgent informational inquiry.', 3, TRUE, FALSE, FALSE, FALSE),

    -- Incident statuses
    ('01950000-0000-7000-8000-000000020101', '01950000-0000-7000-8000-000000010101', 'new', 'New', NULL, 0, TRUE, FALSE, TRUE, FALSE),
    ('01950000-0000-7000-8000-000000020102', '01950000-0000-7000-8000-000000010101', 'triaged', 'Triaged', NULL, 1, TRUE, FALSE, FALSE, FALSE),
    ('01950000-0000-7000-8000-000000020103', '01950000-0000-7000-8000-000000010101', 'in_progress', 'In Progress', NULL, 2, TRUE, FALSE, FALSE, TRUE),
    ('01950000-0000-7000-8000-000000020104', '01950000-0000-7000-8000-000000010101', 'mitigated', 'Mitigated', NULL, 3, TRUE, FALSE, FALSE, FALSE),
    ('01950000-0000-7000-8000-000000020105', '01950000-0000-7000-8000-000000010101', 'resolved', 'Resolved', NULL, 4, TRUE, FALSE, FALSE, FALSE),
    ('01950000-0000-7000-8000-000000020106', '01950000-0000-7000-8000-000000010101', 'closed', 'Closed', NULL, 5, TRUE, TRUE, FALSE, FALSE),
    ('01950000-0000-7000-8000-000000020107', '01950000-0000-7000-8000-000000010101', 'cancelled', 'Cancelled', NULL, 6, TRUE, TRUE, FALSE, FALSE),

    -- Change Request statuses
    ('01950000-0000-7000-8000-000000020201', '01950000-0000-7000-8000-000000010201', 'draft', 'Draft', NULL, 0, TRUE, FALSE, TRUE, TRUE),
    ('01950000-0000-7000-8000-000000020202', '01950000-0000-7000-8000-000000010201', 'submitted', 'Submitted', NULL, 1, TRUE, FALSE, FALSE, FALSE),
    ('01950000-0000-7000-8000-000000020203', '01950000-0000-7000-8000-000000010201', 'scheduled', 'Scheduled', NULL, 2, TRUE, FALSE, FALSE, FALSE),
    ('01950000-0000-7000-8000-000000020204', '01950000-0000-7000-8000-000000010201', 'in_progress', 'In Progress', NULL, 3, TRUE, FALSE, FALSE, FALSE),
    ('01950000-0000-7000-8000-000000020205', '01950000-0000-7000-8000-000000010201', 'completed', 'Completed', NULL, 4, TRUE, FALSE, FALSE, FALSE),
    ('01950000-0000-7000-8000-000000020206', '01950000-0000-7000-8000-000000010201', 'closed', 'Closed', NULL, 5, TRUE, TRUE, FALSE, FALSE),
    ('01950000-0000-7000-8000-000000020207', '01950000-0000-7000-8000-000000010201', 'rolled_back', 'Rolled Back', NULL, 6, TRUE, TRUE, FALSE, FALSE),
    ('01950000-0000-7000-8000-000000020208', '01950000-0000-7000-8000-000000010201', 'cancelled', 'Cancelled', NULL, 7, TRUE, TRUE, FALSE, FALSE),

    -- Inquiry statuses
    ('01950000-0000-7000-8000-000000020301', '01950000-0000-7000-8000-000000010301', 'new', 'New', NULL, 0, TRUE, FALSE, TRUE, FALSE),
    ('01950000-0000-7000-8000-000000020302', '01950000-0000-7000-8000-000000010301', 'in_progress', 'In Progress', NULL, 1, TRUE, FALSE, FALSE, TRUE),
    ('01950000-0000-7000-8000-000000020303', '01950000-0000-7000-8000-000000010301', 'waiting_on_requester', 'Waiting On Requester', NULL, 2, TRUE, FALSE, FALSE, FALSE),
    ('01950000-0000-7000-8000-000000020304', '01950000-0000-7000-8000-000000010301', 'answered', 'Answered', NULL, 3, TRUE, FALSE, FALSE, FALSE),
    ('01950000-0000-7000-8000-000000020305', '01950000-0000-7000-8000-000000010301', 'closed', 'Closed', NULL, 4, TRUE, TRUE, FALSE, FALSE),
    ('01950000-0000-7000-8000-000000020306', '01950000-0000-7000-8000-000000010301', 'cancelled', 'Cancelled', NULL, 5, TRUE, TRUE, FALSE, FALSE),

    -- Problem statuses
    ('01950000-0000-7000-8000-000000020401', '01950000-0000-7000-8000-000000010401', 'new', 'New', NULL, 0, TRUE, FALSE, TRUE, FALSE),
    ('01950000-0000-7000-8000-000000020402', '01950000-0000-7000-8000-000000010401', 'investigating', 'Investigating', NULL, 1, TRUE, FALSE, FALSE, TRUE),
    ('01950000-0000-7000-8000-000000020403', '01950000-0000-7000-8000-000000010401', 'root_cause_identified', 'Root Cause Identified', NULL, 2, TRUE, FALSE, FALSE, FALSE),
    ('01950000-0000-7000-8000-000000020404', '01950000-0000-7000-8000-000000010401', 'known_error', 'Known Error', NULL, 3, TRUE, FALSE, FALSE, FALSE),
    ('01950000-0000-7000-8000-000000020405', '01950000-0000-7000-8000-000000010401', 'resolved', 'Resolved', NULL, 4, TRUE, FALSE, FALSE, FALSE),
    ('01950000-0000-7000-8000-000000020406', '01950000-0000-7000-8000-000000010401', 'closed', 'Closed', NULL, 5, TRUE, TRUE, FALSE, FALSE),
    ('01950000-0000-7000-8000-000000020407', '01950000-0000-7000-8000-000000010401', 'cancelled', 'Cancelled', NULL, 6, TRUE, TRUE, FALSE, FALSE),

    -- Release statuses
    ('01950000-0000-7000-8000-000000020501', '01950000-0000-7000-8000-000000010501', 'planned', 'Planned', NULL, 0, TRUE, FALSE, TRUE, TRUE),
    ('01950000-0000-7000-8000-000000020502', '01950000-0000-7000-8000-000000010501', 'building', 'Building', NULL, 1, TRUE, FALSE, FALSE, FALSE),
    ('01950000-0000-7000-8000-000000020503', '01950000-0000-7000-8000-000000010501', 'ready', 'Ready', NULL, 2, TRUE, FALSE, FALSE, FALSE),
    ('01950000-0000-7000-8000-000000020504', '01950000-0000-7000-8000-000000010501', 'deploying', 'Deploying', NULL, 3, TRUE, FALSE, FALSE, FALSE),
    ('01950000-0000-7000-8000-000000020505', '01950000-0000-7000-8000-000000010501', 'deployed', 'Deployed', NULL, 4, TRUE, FALSE, FALSE, FALSE),
    ('01950000-0000-7000-8000-000000020506', '01950000-0000-7000-8000-000000010501', 'closed', 'Closed', NULL, 5, TRUE, TRUE, FALSE, FALSE),
    ('01950000-0000-7000-8000-000000020507', '01950000-0000-7000-8000-000000010501', 'rolled_back', 'Rolled Back', NULL, 6, TRUE, TRUE, FALSE, FALSE),
    ('01950000-0000-7000-8000-000000020508', '01950000-0000-7000-8000-000000010501', 'cancelled', 'Cancelled', NULL, 7, TRUE, TRUE, FALSE, FALSE),

    -- Request statuses
    ('01950000-0000-7000-8000-000000020601', '01950000-0000-7000-8000-000000010601', 'new', 'New', NULL, 0, TRUE, FALSE, TRUE, FALSE),
    ('01950000-0000-7000-8000-000000020602', '01950000-0000-7000-8000-000000010601', 'triaged', 'Triaged', NULL, 1, TRUE, FALSE, FALSE, FALSE),
    ('01950000-0000-7000-8000-000000020603', '01950000-0000-7000-8000-000000010601', 'in_progress', 'In Progress', NULL, 2, TRUE, FALSE, FALSE, TRUE),
    ('01950000-0000-7000-8000-000000020604', '01950000-0000-7000-8000-000000010601', 'waiting_on_requester', 'Waiting On Requester', NULL, 3, TRUE, FALSE, FALSE, FALSE),
    ('01950000-0000-7000-8000-000000020605', '01950000-0000-7000-8000-000000010601', 'fulfilled', 'Fulfilled', NULL, 4, TRUE, FALSE, FALSE, FALSE),
    ('01950000-0000-7000-8000-000000020606', '01950000-0000-7000-8000-000000010601', 'closed', 'Closed', NULL, 5, TRUE, TRUE, FALSE, FALSE),
    ('01950000-0000-7000-8000-000000020607', '01950000-0000-7000-8000-000000010601', 'rejected', 'Rejected', NULL, 6, TRUE, TRUE, FALSE, FALSE),
    ('01950000-0000-7000-8000-000000020608', '01950000-0000-7000-8000-000000010601', 'cancelled', 'Cancelled', NULL, 7, TRUE, TRUE, FALSE, FALSE),

    -- Incident severity options
    ('01950000-0000-7000-8000-000000021101', '01950000-0000-7000-8000-000000011101', 'sev1', 'Sev1', 'Critical outage affecting all users or core revenue/security systems with no workaround.', 0, TRUE, FALSE, FALSE, FALSE),
    ('01950000-0000-7000-8000-000000021102', '01950000-0000-7000-8000-000000011101', 'sev2', 'Sev2', 'Major service degradation or partial outage impacting significant workflows.', 1, TRUE, FALSE, FALSE, FALSE),
    ('01950000-0000-7000-8000-000000021103', '01950000-0000-7000-8000-000000011101', 'sev3', 'Sev3', 'Moderate impact affecting a subset of users or non-critical workflow with a workaround.', 2, TRUE, FALSE, FALSE, FALSE),
    ('01950000-0000-7000-8000-000000021104', '01950000-0000-7000-8000-000000011101', 'sev4', 'Sev4', 'Minor issue or localized glitch with minimal operational impact.', 3, TRUE, FALSE, FALSE, FALSE),

    -- Change Request change_type options
    ('01950000-0000-7000-8000-000000021201', '01950000-0000-7000-8000-000000011201', 'standard', 'Standard', 'Pre-approved, low-risk, repeatable routine change following an established procedure.', 0, TRUE, FALSE, FALSE, FALSE),
    ('01950000-0000-7000-8000-000000021202', '01950000-0000-7000-8000-000000011201', 'normal', 'Normal', 'Non-routine change requiring standard impact review, testing, and approval before execution.', 1, TRUE, FALSE, FALSE, FALSE),
    ('01950000-0000-7000-8000-000000021203', '01950000-0000-7000-8000-000000011201', 'emergency', 'Emergency', 'Urgent change required immediately to resolve or prevent a critical incident or security risk.', 2, TRUE, FALSE, FALSE, FALSE),

    -- Change Request risk_level options
    ('01950000-0000-7000-8000-000000021211', '01950000-0000-7000-8000-000000011202', 'low', 'Low', 'Minimal risk of service disruption; isolated scope and straightforward rollback.', 0, TRUE, FALSE, FALSE, FALSE),
    ('01950000-0000-7000-8000-000000021212', '01950000-0000-7000-8000-000000011202', 'medium', 'Medium', 'Moderate risk; affects shared components or requires coordinated deployment and rollback.', 1, TRUE, FALSE, FALSE, FALSE),
    ('01950000-0000-7000-8000-000000021213', '01950000-0000-7000-8000-000000011202', 'high', 'High', 'High risk of widespread disruption, data impact, or complex rollback.', 2, TRUE, FALSE, FALSE, FALSE),

    -- Inquiry channel options
    ('01950000-0000-7000-8000-000000021301', '01950000-0000-7000-8000-000000011302', 'portal', 'Portal', 'Submitted or tracked through the self-service web portal.', 0, TRUE, FALSE, FALSE, FALSE),
    ('01950000-0000-7000-8000-000000021302', '01950000-0000-7000-8000-000000011302', 'email', 'Email', 'Received via email correspondence or mail support queue.', 1, TRUE, FALSE, FALSE, FALSE),
    ('01950000-0000-7000-8000-000000021303', '01950000-0000-7000-8000-000000011302', 'chat', 'Chat', 'Originated from real-time messaging or live chat support.', 2, TRUE, FALSE, FALSE, FALSE),
    ('01950000-0000-7000-8000-000000021304', '01950000-0000-7000-8000-000000011302', 'phone', 'Phone', 'Originated from a telephone call or voice support interaction.', 3, TRUE, FALSE, FALSE, FALSE);

DO $$
DECLARE
    tbl TEXT;
BEGIN
    IF EXISTS (SELECT 1 FROM pg_publication WHERE pubname = 'powersync') THEN
        FOREACH tbl IN ARRAY ARRAY['ticket_field_definitions', 'ticket_field_options'] LOOP
            IF NOT EXISTS (
                SELECT 1
                FROM pg_publication_tables
                WHERE pubname = 'powersync'
                  AND schemaname = 'public'
                  AND tablename = tbl
            ) THEN
                EXECUTE format('ALTER PUBLICATION powersync ADD TABLE %I', tbl);
            END IF;
        END LOOP;
    END IF;
END
$$;
