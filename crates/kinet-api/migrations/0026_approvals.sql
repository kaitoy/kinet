-- Approval workflows for Change Requests and Requests. A matching policy attaches one approval
-- step to a ticket that enters `trigger_status`, and the ticket may not enter any of
-- `gated_statuses` until the step is approved.
CREATE TABLE approval_policies (
    id UUID PRIMARY KEY,
    tenant_id UUID NOT NULL REFERENCES tenants(id),
    name TEXT NOT NULL,
    ticket_type TEXT NOT NULL CHECK (ticket_type IN ('change_request', 'request')),
    -- Detail field key -> expected value; every entry must match. The API validates it.
    criteria JSONB NOT NULL DEFAULT '{}',
    trigger_status TEXT NOT NULL,
    gated_statuses TEXT[] NOT NULL CHECK (cardinality(gated_statuses) > 0),
    -- Status the ticket moves to by itself after the outcome; NULL leaves it where it is.
    on_approved_status TEXT,
    on_rejected_status TEXT,
    quorum_mode TEXT NOT NULL CHECK (quorum_mode IN ('any', 'all', 'min_count')),
    -- Used by `min_count` only.
    required_count INTEGER NOT NULL DEFAULT 1 CHECK (required_count >= 1),
    step_order INTEGER NOT NULL DEFAULT 1 CHECK (step_order >= 1),
    is_active BOOLEAN NOT NULL DEFAULT TRUE,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    UNIQUE (tenant_id, id)
);

CREATE TABLE approval_policy_approvers (
    policy_id UUID NOT NULL,
    tenant_id UUID NOT NULL REFERENCES tenants(id),
    user_id UUID,
    group_id UUID,
    CHECK (num_nonnulls(user_id, group_id) = 1),
    UNIQUE (policy_id, user_id),
    UNIQUE (policy_id, group_id),
    FOREIGN KEY (tenant_id, policy_id) REFERENCES approval_policies (tenant_id, id) ON DELETE CASCADE,
    FOREIGN KEY (tenant_id, user_id) REFERENCES users (tenant_id, id) ON DELETE CASCADE,
    FOREIGN KEY (tenant_id, group_id) REFERENCES user_groups (tenant_id, id) ON DELETE CASCADE
);

-- One approval step of a ticket. The policy's rules are copied, so later policy edits do not
-- change steps that are already attached.
CREATE TABLE ticket_approvals (
    id UUID PRIMARY KEY,
    tenant_id UUID NOT NULL REFERENCES tenants(id),
    ticket_id UUID NOT NULL,
    policy_id UUID,
    -- Stays TRUE after the policy is deleted, so the step does not turn into an ad-hoc one.
    from_policy BOOLEAN NOT NULL,
    step_order INTEGER NOT NULL CHECK (step_order >= 1),
    title TEXT NOT NULL,
    trigger_status TEXT NOT NULL,
    gated_statuses TEXT[] NOT NULL CHECK (cardinality(gated_statuses) > 0),
    on_approved_status TEXT,
    on_rejected_status TEXT,
    quorum_mode TEXT NOT NULL CHECK (quorum_mode IN ('any', 'all', 'min_count')),
    required_count INTEGER NOT NULL CHECK (required_count >= 1),
    status TEXT NOT NULL DEFAULT 'pending'
        CHECK (status IN ('pending', 'approved', 'rejected', 'cancelled', 'overridden')),
    requested_by UUID NOT NULL,
    decided_at TIMESTAMPTZ,
    -- The ticket's content changed while it was closed: reopening it voids the approval.
    is_stale BOOLEAN NOT NULL DEFAULT FALSE,
    is_archived BOOLEAN NOT NULL DEFAULT FALSE,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    UNIQUE (tenant_id, id),
    FOREIGN KEY (tenant_id, ticket_id) REFERENCES tickets (tenant_id, id),
    FOREIGN KEY (tenant_id, policy_id) REFERENCES approval_policies (tenant_id, id) ON DELETE SET NULL (policy_id),
    FOREIGN KEY (tenant_id, requested_by) REFERENCES users (tenant_id, id)
);

CREATE INDEX idx_ticket_approvals_ticket ON ticket_approvals (ticket_id, step_order);
-- A policy has at most one live step per ticket.
CREATE UNIQUE INDEX idx_ticket_approvals_live_policy
    ON ticket_approvals (ticket_id, policy_id)
    WHERE status <> 'cancelled';

CREATE TABLE ticket_approval_decisions (
    id UUID PRIMARY KEY,
    tenant_id UUID NOT NULL REFERENCES tenants(id),
    approval_id UUID NOT NULL,
    approver_id UUID NOT NULL,
    decision TEXT NOT NULL DEFAULT 'pending' CHECK (decision IN ('pending', 'approved', 'rejected')),
    comment TEXT CHECK (char_length(comment) <= 2000),
    decided_at TIMESTAMPTZ,
    is_archived BOOLEAN NOT NULL DEFAULT FALSE,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    UNIQUE (approval_id, approver_id),
    CHECK (decision <> 'rejected' OR comment IS NOT NULL),
    FOREIGN KEY (tenant_id, approval_id) REFERENCES ticket_approvals (tenant_id, id),
    FOREIGN KEY (tenant_id, approver_id) REFERENCES users (tenant_id, id)
);

CREATE INDEX idx_ticket_approval_decisions_approver
    ON ticket_approval_decisions (approver_id, created_at DESC);

DO $$
DECLARE
    tbl TEXT;
BEGIN
    -- New notification types.
    FOREACH tbl IN ARRAY ARRAY['notifications', 'user_notification_preferences', 'notification_outbox'] LOOP
        EXECUTE format('ALTER TABLE %I DROP CONSTRAINT %I', tbl, tbl || '_notification_type_check');
        EXECUTE format(
            'ALTER TABLE %I ADD CONSTRAINT %I CHECK (notification_type IN (
                 ''ticket_created'', ''ticket_assigned'', ''ticket_group_assigned'',
                 ''ticket_status_changed'', ''public_comment_added'', ''internal_comment_added'',
                 ''priority_escalated'', ''approval_requested'', ''approval_decided''))',
            tbl, tbl || '_notification_type_check'
        );
    END LOOP;

    IF EXISTS (SELECT 1 FROM pg_publication WHERE pubname = 'powersync') THEN
        FOREACH tbl IN ARRAY ARRAY['ticket_approvals', 'ticket_approval_decisions'] LOOP
            IF NOT EXISTS (
                SELECT 1 FROM pg_publication_tables
                WHERE pubname = 'powersync' AND schemaname = 'public' AND tablename = tbl
            ) THEN
                EXECUTE format('ALTER PUBLICATION powersync ADD TABLE %I', tbl);
            END IF;
        END LOOP;
    END IF;
END
$$;
