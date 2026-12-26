-- Schema snapshots read all options of one tenant in display order.
CREATE INDEX idx_ticket_field_options_tenant_order
    ON ticket_field_options (tenant_id, display_order, id);

-- Superseded by the tenant-scoped indexes of 0016.
DROP INDEX idx_tickets_active_updated;
DROP INDEX idx_users_created_at;

-- Never used: impersonation events are looked up by id or listed by started_at.
DROP INDEX idx_impersonation_events_open;
