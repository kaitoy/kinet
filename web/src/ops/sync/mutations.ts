import type { CommonPowerSyncDatabase } from '@powersync/web';
import {
  DEFAULT_TICKET_SCHEMA,
  getDefaultPriority,
  getInitialStatus,
  isClosedStatusFromSchema,
} from '../../shared/ticketSchema';
import {
  validateCommentBodyLength,
  validateDetailTextLength,
  validateDetailsJsonSize,
  validateTicketDescriptionLength,
  validateTicketTitleLength,
} from '../../shared/ticketTextLimits';
import {
  TICKET_KEY_PREFIXES,
  type CommentVisibility,
  type LinkType,
  type Priority,
  type TicketDetailsByType,
  type TicketRecord,
  type TicketSchemaBundle,
  type TicketStatus,
  type TicketType,
} from '../../shared/types';
import { generateUuidV7 } from '../../shared/uuid';
import { editVoidsApproval, findBlockingStep, isEmergencyChange } from '../approvals';
import { parseDetailsJson, parseJsonArray, queryTicketApprovals } from './queries';

export interface CreateTicketInput<T extends TicketType = TicketType> {
  ticket_type: T;
  title: string;
  description?: string;
  status?: TicketStatus<T>;
  priority?: Priority;
  requester_id?: string | null;
  requester_email?: string | null;
  requester_name?: string | null;
  assignee_id?: string | null;
  assignee_group_id?: string | null;
  details?: TicketDetailsByType[T];
}

export interface UpdateTicketPatch {
  title?: string;
  description?: string;
  status?: string;
  priority?: Priority;
  requester_id?: string | null;
  requester_email?: string | null;
  requester_name?: string | null;
  assignee_id?: string | null;
  assignee_group_id?: string | null;
  details?: Record<string, unknown>;
  ticket_type?: TicketType;
}

/** Options of {@link updateTicketOptimistic}. */
export interface UpdateTicketOptions {
  /** Accepts an edit that voids an approval. Set it only where the user is warned beforehand. */
  allowVoidingApproval?: boolean;
}

export interface AddCommentInput {
  ticket_id: string;
  author_id: string;
  visibility: CommentVisibility;
  body: string;
}

export interface AddLinkInput {
  source_ticket_id: string;
  target_ticket_id: string;
  link_type: LinkType;
  created_by: string;
}

function normalizeOptionalEmail(value: string | null | undefined): string | null {
  if (value == null) {
    return null;
  }
  const normalized = value.trim().toLowerCase();
  return normalized.length > 0 ? normalized : null;
}

function normalizeOptionalTrimmed(value: string | null | undefined): string | null {
  if (value == null) {
    return null;
  }
  const trimmed = value.trim();
  return trimmed.length > 0 ? trimmed : null;
}

function validateDetailsForLocalWrite(
  details: Record<string, unknown>,
  schema: TicketSchemaBundle,
  ticketType?: TicketType,
): void {
  for (const [key, value] of Object.entries(details)) {
    if (typeof value !== 'string') {
      continue;
    }
    const matchingFields = schema.fields.filter(
      (field) =>
        field.storage_kind === 'detail' &&
        field.field_key === key &&
        (ticketType === undefined || field.scope === 'global' || field.scope === ticketType),
    );
    if (matchingFields.length === 0) {
      continue;
    }
    const allText = matchingFields.every((field) => field.field_kind === 'text');
    const allTextOrTextarea = matchingFields.every(
      (field) => field.field_kind === 'text' || field.field_kind === 'textarea',
    );
    if (allText) {
      const err = validateDetailTextLength(matchingFields[0].label, 'text', value);
      if (err) {
        throw new Error(err);
      }
    } else if (allTextOrTextarea) {
      const err = validateDetailTextLength(matchingFields[0].label, 'textarea', value);
      if (err) {
        throw new Error(err);
      }
    }
  }

  const sizeError = validateDetailsJsonSize(details);
  if (sizeError) {
    throw new Error(sizeError);
  }
}

/**
 * Optimistically inserts a new ticket row into local OPFS SQLite after validating required
 * fields and backend text/JSON size limits so invalid writes never enter the sync queue.
 */
export async function createTicketOptimistic<T extends TicketType>(
  db: CommonPowerSyncDatabase,
  input: CreateTicketInput<T>,
  schema: TicketSchemaBundle = DEFAULT_TICKET_SCHEMA,
): Promise<string> {
  const title = input.title.trim();
  if (!title) {
    throw new Error('Ticket title is required');
  }
  const titleError = validateTicketTitleLength(title);
  if (titleError) {
    throw new Error(titleError);
  }

  const description = input.description ?? '';
  const descriptionError = validateTicketDescriptionLength(description);
  if (descriptionError) {
    throw new Error(descriptionError);
  }

  const detailsObj = (input.details ?? {}) as Record<string, unknown>;
  validateDetailsForLocalWrite(detailsObj, schema, input.ticket_type);

  const requesterId = input.requester_id ?? null;
  const requesterEmail = normalizeOptionalEmail(input.requester_email);
  const requesterName = normalizeOptionalTrimmed(input.requester_name);
  if (!requesterId && !requesterEmail) {
    throw new Error('Either requester_id or requester_email is required');
  }

  const id = generateUuidV7();
  const placeholderKey = `${TICKET_KEY_PREFIXES[input.ticket_type]}...`;
  const status = input.status ?? getInitialStatus(schema, input.ticket_type);
  const priority = input.priority ?? getDefaultPriority(schema);
  const assigneeId = input.assignee_id ?? null;
  const assigneeGroupId = input.assignee_group_id ?? null;
  const detailsJson = JSON.stringify(detailsObj);
  const nowIso = new Date().toISOString();
  const closedAt = isClosedStatusFromSchema(schema, input.ticket_type, status) ? nowIso : null;

  await db.execute(
    `INSERT INTO tickets (
       id, ticket_key, ticket_type, title, description, status, priority,
       requester_id, requester_email, requester_name, assignee_id,
       assignee_group_id, details, version, created_at, updated_at, closed_at
     ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)`,
    [
      id,
      placeholderKey,
      input.ticket_type,
      title,
      description,
      status,
      priority,
      requesterId,
      requesterEmail,
      requesterName,
      assigneeId,
      assigneeGroupId,
      detailsJson,
      1,
      nowIso,
      nowIso,
      closedAt,
    ],
  );

  return id;
}

/**
 * Rejects a status that an approval step of the ticket still blocks, before the server would.
 * Leaves closed tickets to the server, which reopens unapproved ones in their initial status.
 */
async function assertApproved(
  db: CommonPowerSyncDatabase,
  id: string,
  status: string,
): Promise<void> {
  if (typeof db.getAll !== 'function') {
    return;
  }
  const rows = await db.getAll<{
    title: string;
    status: 'pending' | 'rejected';
    gated_statuses: string;
    current: string;
  }>(
    `SELECT a.title, a.status, a.gated_statuses, t.status AS current
     FROM ticket_approvals a JOIN tickets t ON t.id = a.ticket_id
     WHERE a.ticket_id = ? AND a.status IN ('pending', 'rejected') AND t.closed_at IS NULL
     ORDER BY a.step_order`,
    [id],
  );
  const steps = rows.map((row) => ({
    ...row,
    gated_statuses: parseJsonArray<string>(row.gated_statuses),
  }));
  const blocking = steps.length > 0 && findBlockingStep(steps, steps[0].current, status);
  if (blocking) {
    throw new Error(`"${blocking.title}" must be approved first (currently ${blocking.status}).`);
  }
}

/**
 * Rejects an edit of the title, description, or details that would void an approval. Closed
 * tickets keep their approvals until they are reopened.
 */
async function assertKeepsApproval(
  db: CommonPowerSyncDatabase,
  id: string,
  patch: UpdateTicketPatch,
): Promise<void> {
  const steps = await queryTicketApprovals(db, id);
  // Being an emergency change only ever saves an approval, so read the ticket only if needed.
  if (!editVoidsApproval(steps, false)) {
    return;
  }
  const [ticket] = await db.getAll<{ ticket_type: TicketType; details: string | null }>(
    'SELECT ticket_type, details FROM tickets WHERE id = ? AND closed_at IS NULL',
    [id],
  );
  if (!ticket) {
    return;
  }
  const emergency = isEmergencyChange({
    ticket_type: ticket.ticket_type,
    details: (patch.details ?? parseDetailsJson(ticket.details)) as TicketRecord['details'],
  });
  if (editVoidsApproval(steps, emergency)) {
    throw new Error('This change would void an approval. Open the ticket to edit it.');
  }
}

/**
 * Optimistically updates only the specified columns on a local ticket row after validating
 * backend text and `details` JSON size limits so oversized edits never enter the sync queue.
 * Rejects statuses that still need approval and, unless `options` allow it, edits that would
 * void an approval.
 */
export async function updateTicketOptimistic(
  db: CommonPowerSyncDatabase,
  id: string,
  patch: UpdateTicketPatch,
  schema: TicketSchemaBundle = DEFAULT_TICKET_SCHEMA,
  options: UpdateTicketOptions = {},
): Promise<void> {
  const assignments: string[] = [];
  const params: unknown[] = [];

  if (patch.title !== undefined) {
    const trimmed = patch.title.trim();
    if (!trimmed) {
      throw new Error('Ticket title must not be empty');
    }
    const titleError = validateTicketTitleLength(trimmed);
    if (titleError) {
      throw new Error(titleError);
    }
    assignments.push('title = ?');
    params.push(trimmed);
  }

  if (patch.description !== undefined) {
    const descriptionError = validateTicketDescriptionLength(patch.description);
    if (descriptionError) {
      throw new Error(descriptionError);
    }
    assignments.push('description = ?');
    params.push(patch.description);
  }

  if (patch.status !== undefined) {
    assignments.push('status = ?');
    params.push(patch.status);
  }

  if (patch.priority !== undefined) {
    assignments.push('priority = ?');
    params.push(patch.priority);
  }

  if (patch.requester_id !== undefined) {
    assignments.push('requester_id = ?');
    params.push(patch.requester_id);
  }

  if (patch.requester_email !== undefined) {
    assignments.push('requester_email = ?');
    params.push(normalizeOptionalEmail(patch.requester_email));
  }

  if (patch.requester_name !== undefined) {
    assignments.push('requester_name = ?');
    params.push(normalizeOptionalTrimmed(patch.requester_name));
  }

  if (patch.assignee_id !== undefined) {
    assignments.push('assignee_id = ?');
    params.push(patch.assignee_id);
  }

  if (patch.assignee_group_id !== undefined) {
    assignments.push('assignee_group_id = ?');
    params.push(patch.assignee_group_id);
  }

  if (patch.details !== undefined) {
    validateDetailsForLocalWrite(patch.details, schema, patch.ticket_type);
    assignments.push('details = ?');
    params.push(JSON.stringify(patch.details));
  }

  if (assignments.length === 0) {
    return;
  }
  if (patch.status !== undefined) {
    await assertApproved(db, id, patch.status);
  }
  const contentEdited =
    patch.title !== undefined || patch.description !== undefined || patch.details !== undefined;
  if (contentEdited && !options.allowVoidingApproval) {
    await assertKeepsApproval(db, id, patch);
  }

  const nowIso = new Date().toISOString();
  if (patch.status !== undefined && patch.ticket_type !== undefined) {
    assignments.push('closed_at = ?');
    params.push(isClosedStatusFromSchema(schema, patch.ticket_type, patch.status) ? nowIso : null);
  }

  assignments.push('updated_at = ?');
  params.push(nowIso);
  params.push(id);

  await db.execute(`UPDATE tickets SET ${assignments.join(', ')} WHERE id = ?`, params);
}

/**
 * Optimistically inserts a new ticket comment into local OPFS SQLite after validating
 * non-empty trimmed content and the backend comment length limit.
 */
export async function addCommentOptimistic(
  db: CommonPowerSyncDatabase,
  input: AddCommentInput,
): Promise<string> {
  const body = input.body.trim();
  if (!body) {
    throw new Error('Comment body is required');
  }
  const bodyError = validateCommentBodyLength(body);
  if (bodyError) {
    throw new Error(bodyError);
  }

  const id = generateUuidV7();
  const nowIso = new Date().toISOString();

  await db.execute(
    `INSERT INTO ticket_comments (
       id, ticket_id, author_id, visibility, body, created_at, updated_at
     ) VALUES (?, ?, ?, ?, ?, ?, ?)`,
    [id, input.ticket_id, input.author_id, input.visibility, body, nowIso, nowIso],
  );

  return id;
}

/**
 * Optimistically updates an existing comment body in local OPFS SQLite after validating
 * non-empty trimmed content and the backend comment length limit.
 */
export async function editCommentOptimistic(
  db: CommonPowerSyncDatabase,
  id: string,
  body: string,
): Promise<void> {
  const trimmed = body.trim();
  if (!trimmed) {
    throw new Error('Comment body must not be empty');
  }
  const bodyError = validateCommentBodyLength(trimmed);
  if (bodyError) {
    throw new Error(bodyError);
  }

  const nowIso = new Date().toISOString();
  await db.execute('UPDATE ticket_comments SET body = ?, updated_at = ? WHERE id = ?', [
    trimmed,
    nowIso,
    id,
  ]);
}

export async function addLinkOptimistic(
  db: CommonPowerSyncDatabase,
  input: AddLinkInput,
): Promise<string> {
  if (input.source_ticket_id === input.target_ticket_id) {
    throw new Error('Cannot create a self-link on the same ticket');
  }

  const id = generateUuidV7();
  const nowIso = new Date().toISOString();

  await db.execute(
    `INSERT INTO ticket_links (
       id, source_ticket_id, target_ticket_id, link_type, created_by, created_at
     ) VALUES (?, ?, ?, ?, ?, ?)`,
    [id, input.source_ticket_id, input.target_ticket_id, input.link_type, input.created_by, nowIso],
  );

  return id;
}

/** Optimistically adds `userId` as a watcher of `ticketId`. */
export async function watchTicketOptimistic(
  db: CommonPowerSyncDatabase,
  ticketId: string,
  userId: string,
): Promise<void> {
  await db.execute(
    `INSERT INTO ticket_watchers (id, ticket_id, user_id, role, created_at)
     VALUES (?, ?, ?, 'watcher', ?)`,
    [generateUuidV7(), ticketId, userId, new Date().toISOString()],
  );
}

/** Optimistically removes the operator's own watch, the `ticket_watchers` row `id`. */
export async function deleteWatcherOptimistic(
  db: CommonPowerSyncDatabase,
  id: string,
): Promise<void> {
  await db.execute('DELETE FROM ticket_watchers WHERE id = ?', [id]);
}

export async function deleteLinkOptimistic(
  db: CommonPowerSyncDatabase,
  id: string,
): Promise<void> {
  await db.execute('DELETE FROM ticket_links WHERE id = ?', [id]);
}
