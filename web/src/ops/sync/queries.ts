import { useCallback, useMemo, useState } from 'react';
import { useQuery } from '@powersync/react';
import type { CommonPowerSyncDatabase } from '@powersync/web';
import type { TicketExternalRef } from '@/generated/api/types.gen';
import { normalizeAvatarStyle } from '../../shared/avatarGenerator';
import {
  DEFAULT_TICKET_SCHEMA,
  getAllStatusOptions,
  getPriorityOptions,
  getStatusOptions,
} from '../../shared/ticketSchema';
import {
  TICKET_TYPES,
  isWorkbenchRole,
  type CommentVisibility,
  type FieldKind,
  type FieldScope,
  type LinkType,
  type Priority,
  type StorageKind,
  type TicketAttachmentRecord,
  type TicketCommentRecord,
  type TicketDetailsByType,
  type TicketFieldDefinition,
  type TicketFieldOption,
  type TicketLinkRecord,
  type TicketApprovalRecord,
  type ApprovalDecisionRecord,
  type TicketWatcherRecord,
  type TicketRecord,
  type TicketSchemaBundle,
  type TicketStatus,
  type TicketType,
  type TicketQueueFilter,
  type TicketQueueRecord,
  type UserGroupRecord,
  type UserRecord,
  type UserRole,
} from '../../shared/types';

/** Active sort directive for the local Operator Workbench ticket list. */
export interface TicketListSort {
  /** Built-in column key or `detail:<field_key>` custom detail field key. */
  field: string;
  /** Sort direction (`'asc'` or `'desc'`). */
  direction: 'asc' | 'desc';
}

/** Reactive local SQLite filter and sort state for {@link useActiveTickets}. */
export interface TicketListFilters {
  ticketType?: TicketType | 'all' | '';
  status?: string | 'all' | '';
  assigneeId?: string | 'unassigned' | 'all' | '';
  /**
   * Assignee group ID, `'unassigned'` for tickets without a group, `'all'`/empty for no filter,
   * or a list of group IDs matching any of them (an empty list matches nothing).
   */
  assigneeGroupId?: string | 'unassigned' | 'all' | '' | readonly string[];
  /** Only tickets this user ID watches. */
  watcherId?: string;
  /** Only tickets waiting for this user's approval now. */
  approverId?: string;
  priority?: Priority | 'all' | '';
  search?: string;
  /** Per-column substring filter for `ticket_key`. */
  ticketKey?: string;
  /** Per-column substring filter for `title`. */
  title?: string;
  /** Per-column substring filter for requester name or email. */
  requester?: string;
  /** Per-column filters for dynamic `details` fields, keyed by `field_key`. */
  customFilters?: Record<string, string | string[]>;
  /** Active sort directive, or `null` for default `updated_at DESC`. */
  sort?: TicketListSort | null;
}

export interface TicketLinkWithPeer extends TicketLinkRecord {
  direction: 'outgoing' | 'incoming';
  peer_ticket_id: string;
  peer_ticket_key: string;
  peer_title: string;
  peer_ticket_type?: TicketType;
  peer_status?: string;
}

/** Reactive page-by-page view of the active tickets matching the list filters. */
export interface ActiveTicketsResult {
  /** Loaded tickets: the first rows in sort order, up to the current limit. */
  tickets: TicketRecord[];
  /** Number of all matching tickets, loaded or not. */
  total: number;
  /**
   * Loads the next step of rows; does nothing while a step is loading, after a failed one, or when
   * no rows are left.
   */
  loadMore: () => void;
  isLoading: boolean;
  /** Why the last query failed; `tickets` may then hold older rows. Unset while a query runs. */
  error?: Error;
  /** Runs a failed query again. */
  retry: () => void;
}

export interface TicketDetailResult {
  ticket: TicketRecord | null;
  comments: TicketCommentRecord[];
  links: TicketLinkWithPeer[];
  /** Synced attachment metadata for the ticket and its comments. */
  attachments: TicketAttachmentRecord[];
  /** Watchers and request participants of the ticket, oldest first. */
  watchers: TicketWatcherRecord[];
  /** Approval steps of the ticket, cancelled ones included, in step order. */
  approvals: TicketApprovalRecord[];
  /** Monitoring alert that opened the ticket, if one did. */
  alert: TicketExternalRef | null;
  isLoading: boolean;
  error?: Error;
}

/** Reactive user directory results derived from local synced SQLite `users`. */
export interface UsersDirectoryResult {
  users: UserRecord[];
  usersById: Map<string, UserRecord>;
  operators: UserRecord[];
  isLoading: boolean;
  error?: Error;
}

export interface SqliteTicketRow {
  id: string;
  ticket_key: string;
  ticket_type: string;
  title: string;
  description?: string | null;
  status: string;
  priority: string;
  requester_id: string | null;
  requester_email: string | null;
  requester_name: string | null;
  assignee_id: string | null;
  assignee_group_id: string | null;
  details: string | null;
  version: number | null;
  created_at: string;
  updated_at: string;
  closed_at: string | null;
}

export interface SqliteCommentRow {
  id: string;
  ticket_id: string;
  author_id: string;
  author_display_name: string | null;
  visibility: string;
  body: string;
  created_at: string;
  updated_at: string;
}

/** Raw `ticket_attachments` row read from local SQLite. */
export interface SqliteAttachmentRow {
  id: string;
  ticket_id: string;
  comment_id: string | null;
  uploaded_by: string;
  visibility: string;
  filename: string;
  content_type: string;
  size_bytes: number | null;
  sha256: string;
  created_at: string;
}

export interface SqliteLinkRow {
  id: string;
  source_ticket_id: string;
  target_ticket_id: string;
  link_type: string;
  created_by: string;
  created_at: string;
  direction: 'outgoing' | 'incoming';
  peer_ticket_id: string;
  peer_ticket_key: string | null;
  peer_title: string | null;
  peer_ticket_type: string | null;
  peer_status: string | null;
}

export interface SqliteUserRow {
  id: string;
  display_name: string;
  email: string;
  role: string;
  is_active: number | boolean | null;
  avatar_style?: string | null;
  avatar_updated_at?: string | null;
  updated_at: string;
}

const TICKET_ROW_COMPARATOR = {
  keyBy: (row: SqliteTicketRow) => row.id,
  compareBy: (row: SqliteTicketRow) => JSON.stringify(row),
};

const TICKET_SELECT_COLUMNS = `
  id,
  ticket_key,
  ticket_type,
  title,
  description,
  status,
  priority,
  requester_id,
  requester_email,
  requester_name,
  assignee_id,
  assignee_group_id,
  details,
  version,
  created_at,
  updated_at,
  closed_at
`;

function escapeLikePattern(value: string): string {
  return value.replace(/[\\%_]/g, (match) => `\\${match}`);
}

/** Parses the `details` column of a local ticket row, or returns `{}` if it is malformed. */
export function parseDetailsJson<T extends TicketType>(raw: string | null): TicketDetailsByType[T] {
  if (!raw) {
    return {} as TicketDetailsByType[T];
  }
  try {
    const parsed = JSON.parse(raw) as unknown;
    if (parsed && typeof parsed === 'object' && !Array.isArray(parsed)) {
      return parsed as TicketDetailsByType[T];
    }
  } catch {
    // Fall back to empty details object if local JSON is malformed.
  }
  return {} as TicketDetailsByType[T];
}

export function mapTicketRow(row: SqliteTicketRow): TicketRecord {
  const ticketType = row.ticket_type as TicketType;
  return {
    id: row.id,
    ticket_key: row.ticket_key,
    ticket_type: ticketType,
    title: row.title,
    description: row.description ?? '',
    status: row.status as TicketStatus<typeof ticketType>,
    priority: row.priority as Priority,
    requester_id: row.requester_id,
    requester_email: row.requester_email,
    requester_name: row.requester_name,
    assignee_id: row.assignee_id,
    assignee_group_id: row.assignee_group_id,
    details: parseDetailsJson(row.details),
    version: typeof row.version === 'number' ? row.version : Number(row.version ?? 1),
    is_archived: false,
    created_at: row.created_at,
    updated_at: row.updated_at,
    closed_at: row.closed_at,
  };
}

export function mapCommentRow(row: SqliteCommentRow): TicketCommentRecord {
  return {
    id: row.id,
    ticket_id: row.ticket_id,
    author_id: row.author_id,
    author_display_name: row.author_display_name ?? undefined,
    visibility: row.visibility as CommentVisibility,
    body: row.body,
    is_archived: false,
    created_at: row.created_at,
    updated_at: row.updated_at,
  };
}

/** Map a local SQLite attachment row into a {@link TicketAttachmentRecord}. */
export function mapAttachmentRow(row: SqliteAttachmentRow): TicketAttachmentRecord {
  return {
    id: row.id,
    ticket_id: row.ticket_id,
    comment_id: row.comment_id,
    uploaded_by: row.uploaded_by,
    visibility: row.visibility as CommentVisibility,
    filename: row.filename,
    content_type: row.content_type,
    size_bytes: Number(row.size_bytes ?? 0),
    sha256: row.sha256,
    is_archived: false,
    created_at: row.created_at,
  };
}

export function mapLinkRow(row: SqliteLinkRow): TicketLinkWithPeer {
  return {
    id: row.id,
    source_ticket_id: row.source_ticket_id,
    target_ticket_id: row.target_ticket_id,
    link_type: row.link_type as LinkType,
    created_by: row.created_by,
    is_archived: false,
    created_at: row.created_at,
    direction: row.direction,
    peer_ticket_id: row.peer_ticket_id,
    peer_ticket_key: row.peer_ticket_key ?? 'ARCHIVED',
    peer_title: row.peer_title ?? 'Archived or unsynced ticket',
    peer_ticket_type: (row.peer_ticket_type as TicketType | null) ?? undefined,
    peer_status: row.peer_status ?? undefined,
  };
}

export function mapUserRow(row: SqliteUserRow): UserRecord {
  return {
    id: row.id,
    display_name: row.display_name,
    email: row.email,
    role: row.role as UserRole,
    is_active: Boolean(row.is_active),
    avatar_style: normalizeAvatarStyle(row.avatar_style),
    avatar_updated_at: row.avatar_updated_at ?? null,
    updated_at: row.updated_at,
  };
}

/**
 * Default row limit of {@link buildActiveTicketsQuery}, and the number of rows
 * {@link useActiveTickets} starts with.
 */
export const DEFAULT_ACTIVE_TICKETS_LIMIT = 1000;

/**
 * Columns projected for the workbench ticket list. Intentionally omits `t.description` so large
 * descriptions are only loaded when opening a ticket detail view.
 */
const QUALIFIED_TICKET_LIST_COLUMNS = `
  t.id,
  t.ticket_key,
  t.ticket_type,
  t.title,
  t.status,
  t.priority,
  t.requester_id,
  t.requester_email,
  t.requester_name,
  t.assignee_id,
  t.assignee_group_id,
  t.details,
  t.version,
  t.created_at,
  t.updated_at,
  t.closed_at
`;

const SAFE_DETAIL_KEY_RE = /^[a-z][a-z0-9_]{0,63}$/;

function resolveDetailFieldKind(
  schema: TicketSchemaBundle,
  fieldKey: string,
  ticketType?: TicketType | 'all' | '',
): FieldKind | null {
  let fallback: FieldKind | null = null;
  for (const field of schema.fields) {
    if (field.storage_kind !== 'detail' || field.field_key !== fieldKey) {
      continue;
    }
    if (ticketType && ticketType !== 'all') {
      if (field.scope === ticketType) {
        return field.field_kind;
      }
      if (field.scope === 'global') {
        fallback = field.field_kind;
      }
    } else {
      if (field.scope === 'global') {
        return field.field_kind;
      }
      if (!fallback) {
        fallback = field.field_kind;
      }
    }
  }
  return fallback;
}

function buildOrderedCaseExpr(
  columnExpr: string,
  keys: readonly string[],
  params: string[],
): string {
  if (keys.length === 0) {
    return `LOWER(${columnExpr})`;
  }
  const branches = keys.map((key, idx) => {
    params.push(key);
    return `WHEN ? THEN ${idx}`;
  });
  return `CASE ${columnExpr} ${branches.join(' ')} ELSE 999999 END`;
}

/**
 * Builds a parameterized local SQLite query for active synced tickets supporting
 * global search, built-in and dynamic custom-field column filters, and sorting.
 * With `countOnly`, the query instead returns the matching row count (sort and limit are ignored).
 */
export function buildActiveTicketsQuery(
  filters: TicketListFilters = {},
  schema: TicketSchemaBundle = DEFAULT_TICKET_SCHEMA,
  {
    countOnly = false,
    limit = DEFAULT_ACTIVE_TICKETS_LIMIT,
  }: { countOnly?: boolean; limit?: number } = {},
): {
  sql: string;
  params: string[];
} {
  const clauses: string[] = [];
  const params: string[] = [];

  const trimmedRequester = filters.requester?.trim();
  const sortField = countOnly ? null : (filters.sort?.field ?? null);
  const sortDir: 'ASC' | 'DESC' = filters.sort?.direction === 'asc' ? 'ASC' : 'DESC';
  const needsAssigneeJoin = sortField === 'assignee';
  const needsGroupJoin = sortField === 'assignee_group';
  const needsRequesterJoin = Boolean(trimmedRequester) || sortField === 'requester';

  if (filters.ticketType && filters.ticketType !== 'all') {
    clauses.push('t.ticket_type = ?');
    params.push(filters.ticketType);
  }

  if (filters.status && filters.status !== 'all') {
    clauses.push('t.status = ?');
    params.push(filters.status);
  }

  if (filters.priority && filters.priority !== 'all') {
    clauses.push('t.priority = ?');
    params.push(filters.priority);
  }

  for (const [column, value] of [
    ['t.assignee_id', filters.assigneeId],
    ['t.assignee_group_id', filters.assigneeGroupId],
  ] as const) {
    if (typeof value === 'object') {
      clauses.push(
        value.length > 0 ? `${column} IN (${value.map(() => '?').join(', ')})` : '0 = 1',
      );
      params.push(...value);
    } else if (value === 'unassigned') {
      clauses.push(`${column} IS NULL`);
    } else if (value && value !== 'all') {
      clauses.push(`${column} = ?`);
      params.push(value);
    }
  }

  if (filters.watcherId) {
    clauses.push(
      `t.id IN (SELECT ticket_id FROM ticket_watchers WHERE user_id = ? AND role = 'watcher')`,
    );
    params.push(filters.watcherId);
  }

  if (filters.approverId) {
    clauses.push(
      `t.closed_at IS NULL AND
       t.id IN (SELECT a.ticket_id
                FROM ticket_approval_decisions d
                JOIN ticket_approvals a ON a.id = d.approval_id
                WHERE d.approver_id = ? AND d.decision = 'pending' AND a.status = 'pending'
                  AND NOT EXISTS (SELECT 1 FROM ticket_approvals e
                                  WHERE e.ticket_id = a.ticket_id AND e.status = 'pending'
                                    AND e.step_order < a.step_order))`,
    );
    params.push(filters.approverId);
  }

  const trimmedTicketKey = filters.ticketKey?.trim();
  if (trimmedTicketKey) {
    clauses.push(`LOWER(t.ticket_key) LIKE ? ESCAPE '\\'`);
    params.push(`%${escapeLikePattern(trimmedTicketKey.toLowerCase())}%`);
  }

  const trimmedTitle = filters.title?.trim();
  if (trimmedTitle) {
    clauses.push(`LOWER(t.title) LIKE ? ESCAPE '\\'`);
    params.push(`%${escapeLikePattern(trimmedTitle.toLowerCase())}%`);
  }

  if (trimmedRequester) {
    const pattern = `%${escapeLikePattern(trimmedRequester.toLowerCase())}%`;
    clauses.push(
      `(LOWER(COALESCE(t.requester_name, '')) LIKE ? ESCAPE '\\'` +
        ` OR LOWER(COALESCE(t.requester_email, '')) LIKE ? ESCAPE '\\'` +
        ` OR LOWER(COALESCE(requester_u.display_name, '')) LIKE ? ESCAPE '\\'` +
        ` OR LOWER(COALESCE(requester_u.email, '')) LIKE ? ESCAPE '\\')`,
    );
    params.push(pattern, pattern, pattern, pattern);
  }

  const trimmedSearch = filters.search?.trim();
  if (trimmedSearch) {
    const pattern = `%${escapeLikePattern(trimmedSearch.toLowerCase())}%`;
    clauses.push(
      `(LOWER(t.ticket_key) LIKE ? ESCAPE '\\'` +
        ` OR LOWER(t.title) LIKE ? ESCAPE '\\'` +
        ` OR LOWER(COALESCE(t.description, '')) LIKE ? ESCAPE '\\'` +
        ` OR LOWER(COALESCE(t.requester_email, '')) LIKE ? ESCAPE '\\'` +
        ` OR LOWER(COALESCE(t.requester_name, '')) LIKE ? ESCAPE '\\')`,
    );
    params.push(pattern, pattern, pattern, pattern, pattern);
  }

  if (filters.customFilters) {
    for (const [fieldKey, rawVal] of Object.entries(filters.customFilters)) {
      if (!SAFE_DETAIL_KEY_RE.test(fieldKey)) {
        continue;
      }
      const kind = resolveDetailFieldKind(schema, fieldKey, filters.ticketType);
      if (!kind) {
        continue;
      }
      const jsonPath = `$.${fieldKey}`;
      if (kind === 'multi_select') {
        const selected = Array.isArray(rawVal)
          ? rawVal.map((v) => v.trim()).filter(Boolean)
          : [];
        for (const optionKey of selected) {
          clauses.push(
            `EXISTS (SELECT 1 FROM json_each(t.details, ?) WHERE value = ?)`,
          );
          params.push(jsonPath, optionKey);
        }
      } else if (kind === 'boolean') {
        const val = typeof rawVal === 'string' ? rawVal.trim() : '';
        if (val === 'true') {
          clauses.push(
            `(json_extract(t.details, ?) = 1 OR LOWER(CAST(json_extract(t.details, ?) AS TEXT)) = 'true')`,
          );
          params.push(jsonPath, jsonPath);
        } else if (val === 'false') {
          clauses.push(
            `(json_extract(t.details, ?) = 0 OR LOWER(CAST(json_extract(t.details, ?) AS TEXT)) = 'false')`,
          );
          params.push(jsonPath, jsonPath);
        }
      } else if (kind === 'select') {
        const val = typeof rawVal === 'string' ? rawVal.trim() : '';
        if (val) {
          clauses.push(`json_extract(t.details, ?) = ?`);
          params.push(jsonPath, val);
        }
      } else {
        const val = typeof rawVal === 'string' ? rawVal.trim() : '';
        if (val) {
          clauses.push(
            `LOWER(CAST(COALESCE(json_extract(t.details, ?), '') AS TEXT)) LIKE ? ESCAPE '\\'`,
          );
          params.push(jsonPath, `%${escapeLikePattern(val.toLowerCase())}%`);
        }
      }
    }
  }

  const joins: string[] = [];
  if (needsAssigneeJoin) {
    joins.push('LEFT JOIN users assignee_u ON assignee_u.id = t.assignee_id');
  }
  if (needsGroupJoin) {
    joins.push('LEFT JOIN user_groups assignee_g ON assignee_g.id = t.assignee_group_id');
  }
  if (needsRequesterJoin) {
    joins.push('LEFT JOIN users requester_u ON requester_u.id = t.requester_id');
  }
  const joinClause = joins.length > 0 ? ` ${joins.join(' ')}` : '';
  const whereClause = clauses.length > 0 ? ` WHERE ${clauses.join(' AND ')}` : '';
  if (countOnly) {
    return { sql: `SELECT COUNT(*) FROM tickets t${joinClause}${whereClause}`, params };
  }

  let orderExpr = `t.updated_at DESC, t.id DESC`;
  if (sortField) {
    if (sortField.startsWith('detail:')) {
      const detailKey = sortField.slice('detail:'.length);
      const detailKind = SAFE_DETAIL_KEY_RE.test(detailKey)
        ? resolveDetailFieldKind(schema, detailKey, filters.ticketType)
        : null;
      if (detailKind && detailKind !== 'multi_select') {
        const jsonPath = `$.${detailKey}`;
        if (detailKind === 'number') {
          orderExpr =
            `CASE WHEN json_extract(t.details, ?) IS NULL OR CAST(json_extract(t.details, ?) AS TEXT) = '' THEN 1 ELSE 0 END ASC, ` +
            `CAST(json_extract(t.details, ?) AS REAL) ${sortDir}, t.id ${sortDir}`;
          params.push(jsonPath, jsonPath, jsonPath);
        } else if (detailKind === 'boolean') {
          orderExpr =
            `CASE WHEN json_extract(t.details, ?) IS NULL OR CAST(json_extract(t.details, ?) AS TEXT) = '' THEN 1 ELSE 0 END ASC, ` +
            `CASE WHEN json_extract(t.details, ?) IN (1, 'true') THEN 1 WHEN json_extract(t.details, ?) IN (0, 'false') THEN 0 ELSE NULL END ${sortDir}, t.id ${sortDir}`;
          params.push(jsonPath, jsonPath, jsonPath, jsonPath);
        } else {
          orderExpr =
            `CASE WHEN json_extract(t.details, ?) IS NULL OR CAST(json_extract(t.details, ?) AS TEXT) = '' THEN 1 ELSE 0 END ASC, ` +
            `LOWER(CAST(json_extract(t.details, ?) AS TEXT)) ${sortDir}, t.id ${sortDir}`;
          params.push(jsonPath, jsonPath, jsonPath);
        }
      }
    } else {
      switch (sortField) {
        case 'ticket_key':
          orderExpr =
            `SUBSTR(t.ticket_key, 1, INSTR(t.ticket_key, '-')) ${sortDir}, ` +
            `CAST(SUBSTR(t.ticket_key, INSTR(t.ticket_key, '-') + 1) AS INTEGER) ${sortDir}, ` +
            `t.ticket_key ${sortDir}, t.id ${sortDir}`;
          break;
        case 'ticket_type':
          orderExpr = `t.ticket_type ${sortDir}, t.id ${sortDir}`;
          break;
        case 'title':
          orderExpr = `LOWER(t.title) ${sortDir}, t.id ${sortDir}`;
          break;
        case 'status': {
          const statusKeys =
            filters.ticketType && filters.ticketType !== 'all'
              ? getStatusOptions(schema, filters.ticketType).map((o) => o.option_key)
              : getAllStatusOptions(schema).map((o) => o.option_key);
          const caseExpr = buildOrderedCaseExpr('t.status', statusKeys, params);
          orderExpr = `${caseExpr} ${sortDir}, LOWER(t.status) ${sortDir}, t.id ${sortDir}`;
          break;
        }
        case 'priority': {
          const priorityKeys = getPriorityOptions(schema).map((o) => o.option_key);
          const caseExpr = buildOrderedCaseExpr('t.priority', priorityKeys, params);
          orderExpr = `${caseExpr} ${sortDir}, LOWER(t.priority) ${sortDir}, t.id ${sortDir}`;
          break;
        }
        case 'assignee':
          orderExpr =
            `CASE WHEN t.assignee_id IS NULL THEN 1 ELSE 0 END ASC, ` +
            `LOWER(COALESCE(assignee_u.display_name, '')) ${sortDir}, t.id ${sortDir}`;
          break;
        case 'assignee_group':
          orderExpr =
            `CASE WHEN t.assignee_group_id IS NULL THEN 1 ELSE 0 END ASC, ` +
            `LOWER(COALESCE(assignee_g.name, '')) ${sortDir}, t.id ${sortDir}`;
          break;
        case 'requester':
          orderExpr =
            `CASE WHEN COALESCE(NULLIF(t.requester_name, ''), NULLIF(requester_u.display_name, ''), NULLIF(t.requester_email, ''), NULLIF(requester_u.email, '')) IS NULL THEN 1 ELSE 0 END ASC, ` +
            `LOWER(COALESCE(NULLIF(t.requester_name, ''), NULLIF(requester_u.display_name, ''), NULLIF(t.requester_email, ''), NULLIF(requester_u.email, ''), '')) ${sortDir}, t.id ${sortDir}`;
          break;
        case 'created_at':
          orderExpr = `t.created_at ${sortDir}, t.id ${sortDir}`;
          break;
        case 'updated_at':
          orderExpr = `t.updated_at ${sortDir}, t.id ${sortDir}`;
          break;
        default:
          orderExpr = `t.updated_at DESC, t.id DESC`;
          break;
      }
    }
  }

  return {
    sql: `SELECT ${QUALIFIED_TICKET_LIST_COLUMNS} FROM tickets t${joinClause}${whereClause} ORDER BY ${orderExpr} LIMIT ${limit}`,
    params,
  };
}

/**
 * Subscribes reactively to local SQLite active tickets matching `filters` and `schema`.
 * Starts with {@link DEFAULT_ACTIVE_TICKETS_LIMIT} rows and doubles the limit with each `loadMore`;
 * any change to the filters or sort starts over.
 */
export function useActiveTickets(
  filters: TicketListFilters = {},
  schema: TicketSchemaBundle = DEFAULT_TICKET_SCHEMA,
): ActiveTicketsResult {
  const filtersKey = JSON.stringify(filters);
  const [page, setPage] = useState({ filtersKey, limit: DEFAULT_ACTIVE_TICKETS_LIMIT });
  if (page.filtersKey !== filtersKey) {
    setPage({ filtersKey, limit: DEFAULT_ACTIVE_TICKETS_LIMIT });
  }
  const { limit } = page;

  const { sql, params } = useMemo(
    () => buildActiveTicketsQuery(filters, schema, { limit }),
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [filtersKey, schema, limit],
  );
  // eslint-disable-next-line react-hooks/exhaustive-deps
  const countFilterSets = useMemo(() => [filters], [filtersKey]);
  const [count] = useTicketCounts(countFilterSets, schema);

  const result = useQuery<SqliteTicketRow>(sql, params, {
    rowComparator: TICKET_ROW_COMPARATOR,
  });

  const tickets = useMemo(() => result.data.map(mapTicketRow), [result.data]);

  const loaded = tickets.length;
  // Until a changed query has its first result, PowerSync keeps returning the previous query's rows.
  const isStale = result.fetchReason === 'settings-changed';
  const loadMore = useCallback(() => {
    // A full page means there may be more. Every step reads all rows again, so double the limit to
    // keep the total work linear.
    if (!isStale && !result.error && loaded === limit) {
      setPage({ filtersKey, limit: limit * 2 });
    }
  }, [filtersKey, isStale, limit, loaded, result.error]);
  // PowerSync runs a failed query again only when its SQL changes, so ask for one more row.
  const retry = useCallback(() => setPage({ filtersKey, limit: limit + 1 }), [filtersKey, limit]);

  return {
    tickets,
    total: Math.max(count, loaded),
    loadMore,
    isLoading: result.isLoading,
    // PowerSync keeps the old error until a query succeeds.
    error: result.isFetching ? undefined : result.error,
    retry,
  };
}

export interface QueryTicketCandidatesOptions {
  search?: string;
  excludeTicketId?: string;
  limit?: number;
}

export async function querySyncedTicketCandidates(
  db: CommonPowerSyncDatabase,
  options: QueryTicketCandidatesOptions = {},
): Promise<TicketRecord[]> {
  const clauses: string[] = [];
  const params: (string | number)[] = [];

  if (options.excludeTicketId) {
    clauses.push('id != ?');
    params.push(options.excludeTicketId);
  }

  const trimmedSearch = options.search?.trim();
  if (trimmedSearch) {
    const pattern = `%${escapeLikePattern(trimmedSearch.toLowerCase())}%`;
    clauses.push(
      `(LOWER(ticket_key) LIKE ? ESCAPE '\\' OR LOWER(title) LIKE ? ESCAPE '\\')`,
    );
    params.push(pattern, pattern);
  }

  const limit = Math.max(1, Math.min(options.limit ?? 50, 100));
  params.push(limit);

  const whereClause = clauses.length > 0 ? `WHERE ${clauses.join(' AND ')}` : '';
  const sql = `SELECT ${TICKET_SELECT_COLUMNS} FROM tickets ${whereClause} ORDER BY updated_at DESC, id DESC LIMIT ?`;
  const rows = await db.getAll<SqliteTicketRow>(sql, params);
  return rows.map(mapTicketRow);
}

const SINGLE_TICKET_SQL = `SELECT ${TICKET_SELECT_COLUMNS} FROM tickets WHERE id = ? LIMIT 1`;

const TICKET_COMMENTS_SQL = `
  SELECT
    c.id,
    c.ticket_id,
    c.author_id,
    u.display_name AS author_display_name,
    c.visibility,
    c.body,
    c.created_at,
    c.updated_at
  FROM ticket_comments c
  LEFT JOIN users u ON u.id = c.author_id
  WHERE c.ticket_id = ?
  ORDER BY c.created_at ASC, c.id ASC
`;

const TICKET_ATTACHMENTS_SQL = `
  SELECT id, ticket_id, comment_id, uploaded_by, visibility, filename,
         content_type, size_bytes, sha256, created_at
  FROM ticket_attachments
  WHERE ticket_id = ?
  ORDER BY created_at ASC, id ASC
`;

const TICKET_WATCHERS_SQL = `
  SELECT id, ticket_id, user_id, email, role, created_at
  FROM ticket_watchers
  WHERE ticket_id = ?
  ORDER BY created_at ASC, id ASC
`;

const TICKET_APPROVALS_SQL = `
  SELECT
    a.id, a.ticket_id, a.from_policy, a.step_order, a.title, a.gated_statuses,
    a.required_count, a.status, a.created_at,
    (SELECT json_group_array(json_object(
              'id', d.id, 'approver_id', d.approver_id, 'decision', d.decision,
              'comment', d.comment, 'decided_at', d.decided_at))
     FROM ticket_approval_decisions d
     WHERE d.approval_id = a.id) AS decisions
  FROM ticket_approvals a
  WHERE a.ticket_id = ?
  ORDER BY a.step_order ASC, a.created_at ASC, a.id ASC
`;

/** Raw `ticket_approvals` row with its aggregated votes read from local SQLite. */
type SqliteApprovalRow = Omit<
  TicketApprovalRecord,
  'from_policy' | 'gated_statuses' | 'decisions'
> & {
  from_policy: number | boolean | null;
  gated_statuses: string | null;
  decisions: string | null;
};

/** Parses a JSON array column, treating missing or malformed text as empty. */
export function parseJsonArray<T>(raw: string | null): T[] {
  const parsed = parseSqliteJsonValue(raw);
  return Array.isArray(parsed) ? (parsed as T[]) : [];
}

/** Converts a raw `ticket_approvals` row to the shape the REST API returns. */
export function mapApprovalRow(row: SqliteApprovalRow): TicketApprovalRecord {
  return {
    ...row,
    from_policy: parseSqliteBool(row.from_policy),
    gated_statuses: parseJsonArray<string>(row.gated_statuses),
    // UUIDv7 IDs sort by creation, that is in the order the approvers were added.
    decisions: parseJsonArray<ApprovalDecisionRecord>(row.decisions).sort((a, b) =>
      a.id < b.id ? -1 : 1,
    ),
  };
}

/** Reads the approval steps of a ticket once from local SQLite. */
export async function queryTicketApprovals(
  db: CommonPowerSyncDatabase,
  ticketId: string,
): Promise<TicketApprovalRecord[]> {
  if (typeof db.getAll !== 'function') {
    return [];
  }
  const rows = await db.getAll<SqliteApprovalRow>(TICKET_APPROVALS_SQL, [ticketId]);
  return rows.map(mapApprovalRow);
}

const TICKET_ALERT_SQL = `
  SELECT integration_name, source, fingerprint, url, severity, occurrence_count,
         last_fired_at, resolved_at
  FROM ticket_external_refs
  WHERE id = ?
`;

const TICKET_LINKS_SQL = `
  SELECT
    l.id,
    l.source_ticket_id,
    l.target_ticket_id,
    l.link_type,
    l.created_by,
    l.created_at,
    CASE WHEN l.source_ticket_id = ? THEN 'outgoing' ELSE 'incoming' END AS direction,
    CASE WHEN l.source_ticket_id = ? THEN l.target_ticket_id ELSE l.source_ticket_id END AS peer_ticket_id,
    peer.ticket_key AS peer_ticket_key,
    peer.title AS peer_title,
    peer.ticket_type AS peer_ticket_type,
    peer.status AS peer_status
  FROM ticket_links l
  LEFT JOIN tickets peer
    ON peer.id = CASE
      WHEN l.source_ticket_id = ? THEN l.target_ticket_id
      ELSE l.source_ticket_id
    END
  WHERE l.source_ticket_id = ? OR l.target_ticket_id = ?
  ORDER BY l.created_at ASC, l.id ASC
`;

export function useTicketDetail(id: string | null): TicketDetailResult {
  const active = id !== null && id.length > 0;
  const singleParams = useMemo(() => (active ? [id] : []), [active, id]);
  const linkParams = useMemo(() => (active ? [id, id, id, id, id] : []), [active, id]);

  const ticketResult = useQuery<SqliteTicketRow>(SINGLE_TICKET_SQL, singleParams, { active });
  const commentsResult = useQuery<SqliteCommentRow>(TICKET_COMMENTS_SQL, singleParams, { active });
  const linksResult = useQuery<SqliteLinkRow>(TICKET_LINKS_SQL, linkParams, { active });
  const attachmentsResult = useQuery<SqliteAttachmentRow>(TICKET_ATTACHMENTS_SQL, singleParams, {
    active,
  });
  const watchersResult = useQuery<TicketWatcherRecord>(TICKET_WATCHERS_SQL, singleParams, {
    active,
  });

  const approvalsResult = useQuery<SqliteApprovalRow>(TICKET_APPROVALS_SQL, singleParams, {
    active,
  });

  const alertResult = useQuery<TicketExternalRef>(TICKET_ALERT_SQL, singleParams, { active });

  const ticket = useMemo(
    () => (active && ticketResult.data.length > 0 ? mapTicketRow(ticketResult.data[0]) : null),
    [active, ticketResult.data],
  );
  const comments = useMemo(
    () => (active ? commentsResult.data.map(mapCommentRow) : []),
    [active, commentsResult.data],
  );
  const links = useMemo(
    () => (active ? linksResult.data.map(mapLinkRow) : []),
    [active, linksResult.data],
  );
  const attachments = useMemo(
    () => (active ? attachmentsResult.data.map(mapAttachmentRow) : []),
    [active, attachmentsResult.data],
  );
  const watchers = useMemo(
    () => (active ? watchersResult.data : []),
    [active, watchersResult.data],
  );
  const approvals = useMemo(
    () => (active ? approvalsResult.data.map(mapApprovalRow) : []),
    [active, approvalsResult.data],
  );

  return {
    ticket,
    comments,
    links,
    attachments,
    watchers,
    approvals,
    alert: (active && alertResult.data[0]) || null,
    isLoading:
      active && (ticketResult.isLoading || commentsResult.isLoading || linksResult.isLoading),
    error: ticketResult.error ?? commentsResult.error ?? linksResult.error,
  };
}

const USERS_DIRECTORY_SQL = `
  SELECT id, display_name, email, role, is_active, avatar_style, avatar_updated_at, updated_at
  FROM users
  ORDER BY display_name ASC, email ASC
`;

/**
 * Subscribes reactively to synced user accounts in local SQLite and partitions
 * active workbench-eligible accounts (`admin` and `operator`) into `operators`.
 */
export function useUsersDirectory(): UsersDirectoryResult {
  const result = useQuery<SqliteUserRow>(USERS_DIRECTORY_SQL);

  return useMemo(() => {
    const users = result.data.map(mapUserRow);
    const usersById = new Map<string, UserRecord>();
    const operators: UserRecord[] = [];
    for (const user of users) {
      usersById.set(user.id, user);
      if (isWorkbenchRole(user.role) && user.is_active) {
        operators.push(user);
      }
    }
    return {
      users,
      usersById,
      operators,
      isLoading: result.isLoading,
      error: result.error,
    };
  }, [result.data, result.isLoading, result.error]);
}

/** Raw `user_groups` row with aggregated member IDs read from local SQLite. */
interface SqliteUserGroupRow {
  id: string;
  name: string;
  slug: string;
  description: string | null;
  is_active: number | boolean | null;
  member_ids: string | null;
  created_at: string;
  updated_at: string;
}

const USER_GROUPS_SQL = `
  SELECT g.id, g.name, g.slug, g.description, g.is_active, g.created_at, g.updated_at,
         (SELECT json_group_array(m.user_id) FROM user_group_members m WHERE m.group_id = g.id) AS member_ids
  FROM user_groups g
  ORDER BY LOWER(g.name) ASC, g.id ASC
`;

/** Reactive user group directory derived from local synced SQLite `user_groups`. */
export interface UserGroupsResult {
  groups: UserGroupRecord[];
  isLoading: boolean;
  error?: Error;
}

/** Subscribes reactively to synced user groups (with member IDs) in local SQLite. */
export function useUserGroups(): UserGroupsResult {
  const result = useQuery<SqliteUserGroupRow>(USER_GROUPS_SQL);
  return useMemo(() => {
    const groups = result.data.map(
      (row): UserGroupRecord => ({
        id: row.id,
        name: row.name,
        slug: row.slug,
        description: row.description ?? '',
        is_active: Boolean(row.is_active),
        member_ids: row.member_ids ? (JSON.parse(row.member_ids) as string[]) : [],
        created_at: row.created_at,
        updated_at: row.updated_at,
      }),
    );
    return {
      groups,
      isLoading: result.isLoading,
      error: result.error,
    };
  }, [result.data, result.isLoading, result.error]);
}

/** Raw `ticket_queues` row read from local SQLite. */
interface SqliteTicketQueueRow {
  id: string;
  name: string;
  description: string | null;
  group_id: string | null;
  filter_definition: string | null;
  display_order: number | null;
  is_active: number | boolean | null;
  created_at: string;
  updated_at: string;
}

const TICKET_QUEUES_SQL = `
  SELECT id, name, description, group_id, filter_definition, display_order, is_active,
         created_at, updated_at
  FROM ticket_queues
  ORDER BY display_order ASC, LOWER(name) ASC, id ASC
`;

/** Subscribes reactively to all synced ticket queues (active and inactive) in sidebar order. */
export function useTicketQueues(): { queues: TicketQueueRecord[]; isLoading: boolean } {
  const result = useQuery<SqliteTicketQueueRow>(TICKET_QUEUES_SQL);
  return useMemo(
    () => ({
      queues: result.data.map(
        (row): TicketQueueRecord => ({
          id: row.id,
          name: row.name,
          description: row.description ?? '',
          group_id: row.group_id,
          filter_definition: parseDetailsJson(row.filter_definition) as TicketQueueFilter,
          display_order: Number(row.display_order ?? 0),
          is_active: parseSqliteBool(row.is_active),
          created_at: row.created_at,
          updated_at: row.updated_at,
        }),
      ),
      isLoading: result.isLoading,
    }),
    [result.data, result.isLoading],
  );
}

/**
 * Builds one SQLite query returning `(idx, count)` rows: the active ticket count for each filter
 * set (non-empty), in input order. Each count reuses {@link buildActiveTicketsQuery}.
 */
export function buildTicketCountsQuery(
  filterSets: readonly TicketListFilters[],
  schema: TicketSchemaBundle,
): { sql: string; params: string[] } {
  // ponytail: one tickets scan per filter set; fold into COUNT(*) FILTER (WHERE ...) if queues grow large.
  const params: string[] = [];
  const parts = filterSets.map((filters, idx) => {
    const query = buildActiveTicketsQuery(filters, schema, { countOnly: true });
    params.push(...query.params);
    return `SELECT ${idx} AS idx, (${query.sql}) AS count`;
  });
  return { sql: parts.join(' UNION ALL '), params };
}

const TICKET_COUNTS_ROW_COMPARATOR = {
  keyBy: (row: { idx: number }) => String(row.idx),
  compareBy: (row: { count: number }) => String(row.count),
};

/** Reactively counts active local tickets for each non-empty list of filter sets, in input order. */
export function useTicketCounts(
  filterSets: readonly TicketListFilters[],
  schema: TicketSchemaBundle,
): number[] {
  const { sql, params } = useMemo(
    () => buildTicketCountsQuery(filterSets, schema),
    [filterSets, schema],
  );
  const result = useQuery<{ idx: number; count: number }>(sql, params, {
    rowComparator: TICKET_COUNTS_ROW_COMPARATOR,
  });
  return useMemo(() => {
    const counts = filterSets.map(() => 0);
    for (const row of result.data) {
      counts[Number(row.idx)] = Number(row.count);
    }
    return counts;
  }, [filterSets, result.data]);
}

/** Raw SQLite row returned by grouping active tickets by `ticket_type`. */
export interface SqliteTicketTypeCountRow {
  ticket_type: string;
  count: number | string;
}

/** Reactive active ticket counts across all ITSM ticket types. */
export interface ActiveTicketCountsResult {
  total: number;
  countsByType: Record<TicketType, number>;
  isLoading: boolean;
  error?: Error;
}

/** Lightweight ticket metadata used to render open workspace detail tabs. */
export interface TicketTabSummary {
  id: string;
  ticket_key: string;
  ticket_type: TicketType;
  title: string;
  status: string;
  priority: Priority;
}

/** Raw SQLite row for lightweight ticket tab summaries. */
export interface SqliteTicketSummaryRow {
  id: string;
  ticket_key: string;
  ticket_type: string;
  title: string;
  status: string;
  priority: string;
}

/** Reactive map of open ticket summaries keyed by ticket ID. */
export interface TicketSummariesResult {
  summariesById: Map<string, TicketTabSummary>;
  isLoading: boolean;
  error?: Error;
}

const ACTIVE_TICKET_COUNTS_BY_TYPE_SQL = `
  SELECT ticket_type, COUNT(*) AS count
  FROM tickets
  GROUP BY ticket_type
`;

const TICKET_COUNT_ROW_COMPARATOR = {
  keyBy: (row: SqliteTicketTypeCountRow) => row.ticket_type,
  compareBy: (row: SqliteTicketTypeCountRow) => String(row.count),
};

const TICKET_SUMMARY_ROW_COMPARATOR = {
  keyBy: (row: SqliteTicketSummaryRow) => row.id,
  compareBy: (row: SqliteTicketSummaryRow) =>
    `${row.ticket_key}\0${row.ticket_type}\0${row.title}\0${row.status}\0${row.priority}`,
};

/**
 * Aggregates grouped SQLite `ticket_type` count rows into a complete record covering all
 * ITSM ticket types along with the total active count.
 */
export function aggregateTicketCountsByType(
  rows: readonly SqliteTicketTypeCountRow[],
): { total: number; countsByType: Record<TicketType, number> } {
  const countsByType: Record<TicketType, number> = {
    incident: 0,
    change_request: 0,
    inquiry: 0,
    problem: 0,
    release: 0,
    request: 0,
  };
  let total = 0;

  for (const row of rows) {
    const count = Number(row.count ?? 0);
    if (!Number.isFinite(count) || count < 0) {
      continue;
    }
    if ((TICKET_TYPES as readonly string[]).includes(row.ticket_type)) {
      countsByType[row.ticket_type as TicketType] = count;
    }
    total += count;
  }

  return { total, countsByType };
}

/**
 * Subscribes reactively to active ticket counts grouped by `ticket_type` in local SQLite.
 */
export function useActiveTicketCountsByType(): ActiveTicketCountsResult {
  const result = useQuery<SqliteTicketTypeCountRow>(ACTIVE_TICKET_COUNTS_BY_TYPE_SQL, [], {
    rowComparator: TICKET_COUNT_ROW_COMPARATOR,
  });

  return useMemo(() => {
    const { total, countsByType } = aggregateTicketCountsByType(result.data);
    return {
      total,
      countsByType,
      isLoading: result.isLoading,
      error: result.error,
    };
  }, [result.data, result.isLoading, result.error]);
}

/**
 * Builds a parameterized SQLite query for fetching lightweight tab summaries for a set of ticket IDs.
 */
export function buildTicketSummariesByIdsQuery(ids: readonly string[]): {
  sql: string;
  params: string[];
  active: boolean;
} {
  const uniqueIds = Array.from(new Set(ids.filter((id) => id.length > 0)));
  if (uniqueIds.length === 0) {
    return {
      sql: 'SELECT id, ticket_key, ticket_type, title, status, priority FROM tickets WHERE 1 = 0',
      params: [],
      active: false,
    };
  }
  const placeholders = uniqueIds.map(() => '?').join(', ');
  return {
    sql: `SELECT id, ticket_key, ticket_type, title, status, priority FROM tickets WHERE id IN (${placeholders})`,
    params: uniqueIds,
    active: true,
  };
}

/**
 * Subscribes reactively to lightweight ticket metadata (`ticket_key`, `title`, `status`, `priority`)
 * for currently open workspace detail tabs in local SQLite.
 */
export function useTicketSummariesByIds(ids: readonly string[]): TicketSummariesResult {
  const idsKey = ids.join('\0');
  const { sql, params, active } = useMemo(
    () => buildTicketSummariesByIdsQuery(ids),
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [idsKey],
  );

  const result = useQuery<SqliteTicketSummaryRow>(sql, params, {
    active,
    rowComparator: TICKET_SUMMARY_ROW_COMPARATOR,
  });

  const summariesById = useMemo(() => {
    const map = new Map<string, TicketTabSummary>();
    if (!active) {
      return map;
    }
    for (const row of result.data) {
      map.set(row.id, {
        id: row.id,
        ticket_key: row.ticket_key,
        ticket_type: row.ticket_type as TicketType,
        title: row.title,
        status: row.status,
        priority: row.priority as Priority,
      });
    }
    return map;
  }, [active, result.data]);

  return {
    summariesById,
    isLoading: active && result.isLoading,
    error: result.error,
  };
}

interface SqliteFieldDefinitionRow {
  id: string;
  field_key: string;
  label: string;
  scope: string;
  field_kind: string;
  storage_kind: string;
  is_system: number | boolean | null;
  is_required: number | boolean | null;
  default_value: string | null;
  placeholder: string | null;
  display_order: number | null;
  requester_visible: number | boolean | null;
  is_active: number | boolean | null;
  created_at: string;
  updated_at: string;
}

interface SqliteFieldOptionRow {
  id: string;
  field_definition_id: string;
  option_key: string;
  label: string;
  description: string | null;
  display_order: number | null;
  is_active: number | boolean | null;
  is_closed: number | boolean | null;
  is_initial: number | boolean | null;
  is_reopen_target: number | boolean | null;
  created_at: string;
  updated_at: string;
}

const FIELD_DEF_ROW_COMPARATOR = {
  keyBy: (row: SqliteFieldDefinitionRow) => row.id,
  compareBy: (row: SqliteFieldDefinitionRow) => JSON.stringify(row),
};

const FIELD_OPT_ROW_COMPARATOR = {
  keyBy: (row: SqliteFieldOptionRow) => row.id,
  compareBy: (row: SqliteFieldOptionRow) => JSON.stringify(row),
};

function parseSqliteBool(raw: number | boolean | null | undefined): boolean {
  return raw === 1 || raw === true;
}

function parseSqliteJsonValue(raw: string | null | undefined): unknown {
  if (raw === null || raw === undefined || raw === '') {
    return null;
  }
  try {
    return JSON.parse(raw) as unknown;
  } catch {
    return raw;
  }
}

/** Reactive schema result derived from PowerSync-synced `ticket_field_definitions` and `ticket_field_options`. */
export interface TicketSchemaQueryResult {
  schema: TicketSchemaBundle;
  isSynced: boolean;
  isLoading: boolean;
  error?: Error;
}

/**
 * Subscribes reactively to local SQLite `ticket_field_definitions` and `ticket_field_options`
 * for 0ms Operator Workbench rendering, falling back to {@link DEFAULT_TICKET_SCHEMA}
 * before initial sync completes.
 */
export function useTicketSchema(): TicketSchemaQueryResult {
  const defsResult = useQuery<SqliteFieldDefinitionRow>(
    `SELECT id, field_key, label, scope, field_kind, storage_kind, is_system,
            is_required, default_value, placeholder, display_order,
            requester_visible, is_active, created_at, updated_at
     FROM ticket_field_definitions
     ORDER BY scope ASC, display_order ASC, id ASC`,
    [],
    { rowComparator: FIELD_DEF_ROW_COMPARATOR },
  );

  const optsResult = useQuery<SqliteFieldOptionRow>(
    `SELECT id, field_definition_id, option_key, label, description,
            display_order, is_active, is_closed, is_initial, is_reopen_target,
            created_at, updated_at
     FROM ticket_field_options
     ORDER BY display_order ASC, id ASC`,
    [],
    { rowComparator: FIELD_OPT_ROW_COMPARATOR },
  );

  return useMemo(() => {
    if (defsResult.data.length === 0) {
      return {
        schema: DEFAULT_TICKET_SCHEMA,
        isSynced: false,
        isLoading: defsResult.isLoading || optsResult.isLoading,
        error: defsResult.error ?? optsResult.error,
      };
    }

    const optsByField = new Map<string, TicketFieldOption[]>();
    for (const row of optsResult.data) {
      const list = optsByField.get(row.field_definition_id) ?? [];
      list.push({
        id: row.id,
        field_definition_id: row.field_definition_id,
        option_key: row.option_key,
        label: row.label,
        description: row.description ?? null,
        display_order: row.display_order ?? 0,
        is_active: parseSqliteBool(row.is_active),
        is_closed: parseSqliteBool(row.is_closed),
        is_initial: parseSqliteBool(row.is_initial),
        is_reopen_target: parseSqliteBool(row.is_reopen_target),
        created_at: row.created_at,
        updated_at: row.updated_at,
      });
      optsByField.set(row.field_definition_id, list);
    }

    const fields: TicketFieldDefinition[] = defsResult.data.map((row) => ({
      id: row.id,
      field_key: row.field_key,
      label: row.label,
      scope: row.scope as FieldScope,
      field_kind: row.field_kind as FieldKind,
      storage_kind: row.storage_kind as StorageKind,
      is_system: parseSqliteBool(row.is_system),
      is_required: parseSqliteBool(row.is_required),
      default_value: parseSqliteJsonValue(row.default_value),
      placeholder: row.placeholder ?? null,
      display_order: row.display_order ?? 0,
      requester_visible: parseSqliteBool(row.requester_visible),
      is_active: parseSqliteBool(row.is_active),
      created_at: row.created_at,
      updated_at: row.updated_at,
      options: optsByField.get(row.id) ?? [],
    }));

    return {
      schema: { fields },
      isSynced: true,
      isLoading: defsResult.isLoading || optsResult.isLoading,
      error: defsResult.error ?? optsResult.error,
    };
  }, [
    defsResult.data,
    defsResult.isLoading,
    defsResult.error,
    optsResult.data,
    optsResult.isLoading,
    optsResult.error,
  ]);
}
