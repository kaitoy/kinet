import { column, Schema, Table } from '@powersync/web';

const tickets = new Table(
  {
    ticket_key: column.text,
    ticket_type: column.text,
    title: column.text,
    description: column.text,
    status: column.text,
    priority: column.text,
    requester_id: column.text,
    requester_email: column.text,
    requester_name: column.text,
    assignee_id: column.text,
    assignee_group_id: column.text,
    details: column.text,
    version: column.integer,
    created_at: column.text,
    updated_at: column.text,
    closed_at: column.text,
  },
  {
    trackPrevious: true,
    indexes: {
      idx_tickets_updated_at: ['-updated_at'],
      idx_tickets_type_status: ['ticket_type', 'status'],
      idx_tickets_assignee_id: ['assignee_id'],
      idx_tickets_assignee_group_id: ['assignee_group_id'],
      idx_tickets_priority: ['priority'],
      idx_tickets_key: ['ticket_key'],
    },
  },
);

const ticket_comments = new Table(
  {
    ticket_id: column.text,
    author_id: column.text,
    visibility: column.text,
    body: column.text,
    created_at: column.text,
    updated_at: column.text,
  },
  {
    trackPrevious: true,
    indexes: {
      idx_comments_ticket_id: ['ticket_id', 'created_at'],
    },
  },
);

// Attachment metadata only (binary payloads stay in object storage); read-only on the client.
const ticket_attachments = new Table(
  {
    ticket_id: column.text,
    comment_id: column.text,
    uploaded_by: column.text,
    visibility: column.text,
    filename: column.text,
    content_type: column.text,
    size_bytes: column.integer,
    sha256: column.text,
    created_at: column.text,
  },
  {
    indexes: {
      idx_attachments_ticket_id: ['ticket_id', 'created_at'],
    },
  },
);

const ticket_links = new Table(
  {
    source_ticket_id: column.text,
    target_ticket_id: column.text,
    link_type: column.text,
    created_by: column.text,
    created_at: column.text,
  },
  {
    indexes: {
      idx_links_source: ['source_ticket_id'],
      idx_links_target: ['target_ticket_id'],
    },
  },
);

// Watchers and request participants; operators add and remove their own watcher rows.
const ticket_watchers = new Table(
  {
    ticket_id: column.text,
    user_id: column.text,
    email: column.text,
    role: column.text,
    created_at: column.text,
  },
  {
    indexes: {
      idx_watchers_ticket: ['ticket_id'],
      idx_watchers_user: ['user_id'],
    },
  },
);

// Approval steps and votes; read-only on the client (written through REST endpoints).
const ticket_approvals = new Table(
  {
    ticket_id: column.text,
    from_policy: column.integer,
    step_order: column.integer,
    title: column.text,
    gated_statuses: column.text,
    required_count: column.integer,
    status: column.text,
    created_at: column.text,
  },
  {
    indexes: {
      idx_approvals_ticket: ['ticket_id'],
    },
  },
);

const ticket_approval_decisions = new Table(
  {
    approval_id: column.text,
    approver_id: column.text,
    decision: column.text,
    comment: column.text,
    decided_at: column.text,
  },
  {
    indexes: {
      idx_approval_decisions_approval: ['approval_id'],
      idx_approval_decisions_approver: ['approver_id'],
    },
  },
);

// Monitoring alerts by the ID of the ticket they opened; read-only on the client.
const ticket_external_refs = new Table({
  integration_name: column.text,
  source: column.text,
  fingerprint: column.text,
  url: column.text,
  severity: column.text,
  occurrence_count: column.integer,
  last_fired_at: column.text,
  resolved_at: column.text,
});

const users = new Table(
  {
    display_name: column.text,
    email: column.text,
    role: column.text,
    is_active: column.integer,
    avatar_style: column.text,
    avatar_updated_at: column.text,
    updated_at: column.text,
  },
  {
    indexes: {
      idx_users_role_active: ['role', 'is_active'],
    },
  },
);

// Operator assignment groups; read-only on the client (managed via admin REST endpoints).
const user_groups = new Table(
  {
    name: column.text,
    slug: column.text,
    description: column.text,
    is_active: column.integer,
    created_at: column.text,
    updated_at: column.text,
  },
  {
    indexes: {
      idx_user_groups_name: ['name'],
    },
  },
);

const user_group_members = new Table(
  {
    group_id: column.text,
    user_id: column.text,
    created_at: column.text,
  },
  {
    indexes: {
      idx_user_group_members_group: ['group_id'],
      idx_user_group_members_user: ['user_id'],
    },
  },
);

// Admin-defined saved list filters; read-only on the client (managed via admin REST endpoints).
const ticket_queues = new Table({
  name: column.text,
  description: column.text,
  group_id: column.text,
  filter_definition: column.text,
  display_order: column.integer,
  is_active: column.integer,
  created_at: column.text,
  updated_at: column.text,
});

const ticket_field_definitions = new Table(
  {
    field_key: column.text,
    label: column.text,
    scope: column.text,
    field_kind: column.text,
    storage_kind: column.text,
    is_system: column.integer,
    is_required: column.integer,
    default_value: column.text,
    placeholder: column.text,
    display_order: column.integer,
    requester_visible: column.integer,
    is_active: column.integer,
    created_at: column.text,
    updated_at: column.text,
  },
  {
    indexes: {
      idx_field_defs_scope_order: ['scope', 'display_order'],
    },
  },
);

const ticket_field_options = new Table(
  {
    field_definition_id: column.text,
    option_key: column.text,
    label: column.text,
    description: column.text,
    display_order: column.integer,
    is_active: column.integer,
    is_closed: column.integer,
    is_initial: column.integer,
    is_reopen_target: column.integer,
    created_at: column.text,
    updated_at: column.text,
  },
  {
    indexes: {
      idx_field_opts_field_order: ['field_definition_id', 'display_order'],
    },
  },
);

const ops_meta = Table.createLocalOnly({
  value: column.text,
});

export const AppSchema = new Schema({
  tickets,
  ticket_comments,
  ticket_links,
  ticket_attachments,
  ticket_watchers,
  ticket_approvals,
  ticket_approval_decisions,
  ticket_external_refs,
  users,
  user_groups,
  user_group_members,
  ticket_queues,
  ticket_field_definitions,
  ticket_field_options,
  ops_meta,
});

export type Database = (typeof AppSchema)['types'];
export type TicketsRow = Database['tickets'];
export type TicketCommentsRow = Database['ticket_comments'];
export type TicketLinksRow = Database['ticket_links'];
export type TicketAttachmentsRow = Database['ticket_attachments'];
export type TicketWatchersRow = Database['ticket_watchers'];
export type TicketApprovalsRow = Database['ticket_approvals'];
export type TicketApprovalDecisionsRow = Database['ticket_approval_decisions'];
export type TicketExternalRefsRow = Database['ticket_external_refs'];
export type UsersRow = Database['users'];
export type UserGroupsRow = Database['user_groups'];
export type UserGroupMembersRow = Database['user_group_members'];
export type TicketQueuesRow = Database['ticket_queues'];
export type TicketFieldDefinitionsRow = Database['ticket_field_definitions'];
export type TicketFieldOptionsRow = Database['ticket_field_options'];
export type OpsMetaRow = Database['ops_meta'];
