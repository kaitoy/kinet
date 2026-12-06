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

const users = new Table(
  {
    display_name: column.text,
    email: column.text,
    role: column.text,
    is_active: column.integer,
    updated_at: column.text,
  },
  {
    indexes: {
      idx_users_role_active: ['role', 'is_active'],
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
  users,
  ops_meta,
});

export type Database = (typeof AppSchema)['types'];
export type TicketsRow = Database['tickets'];
export type TicketCommentsRow = Database['ticket_comments'];
export type TicketLinksRow = Database['ticket_links'];
export type UsersRow = Database['users'];
export type OpsMetaRow = Database['ops_meta'];
