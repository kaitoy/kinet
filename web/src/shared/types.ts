/**
 * Authorization role assigned to a kinet user account.
 */
export type UserRole = 'admin' | 'operator' | 'requester';

/**
 * Supported user authorization roles aligned with the backend `Role` enum.
 */
export const USER_ROLES = ['admin', 'operator', 'requester'] as const;

/**
 * Human-readable display labels for each user authorization role.
 */
export const USER_ROLE_LABELS: Record<UserRole, string> = {
  admin: 'Admin',
  operator: 'Operator',
  requester: 'Requester',
};

/**
 * Return whether the given role grants access to the Operator Workbench (`/ops/*`).
 */
export function isWorkbenchRole(role: UserRole): boolean {
  return role === 'admin' || role === 'operator';
}

export const TICKET_TYPES = [
  'incident',
  'change_request',
  'inquiry',
  'problem',
  'release',
  'request',
] as const;

export type TicketType = (typeof TICKET_TYPES)[number];

export const PRIORITIES = ['urgent', 'high', 'medium', 'low'] as const;

export type Priority = (typeof PRIORITIES)[number];

export const LINK_TYPES = [
  'caused_by',
  'resolved_by',
  'included_in',
  'duplicates',
  'related_to',
] as const;

export type LinkType = (typeof LINK_TYPES)[number];

export const COMMENT_VISIBILITIES = ['public', 'internal'] as const;

export type CommentVisibility = (typeof COMMENT_VISIBILITIES)[number];

export const TICKET_KEY_PREFIXES = {
  incident: 'INC-',
  change_request: 'CHG-',
  inquiry: 'INQ-',
  problem: 'PRB-',
  release: 'REL-',
  request: 'REQ-',
} as const satisfies Record<TicketType, string>;

export const TICKET_TYPE_LABELS = {
  incident: 'Incident',
  change_request: 'Change Request',
  inquiry: 'Inquiry',
  problem: 'Problem',
  release: 'Release',
  request: 'Request',
} as const satisfies Record<TicketType, string>;

export const OPEN_STATUSES = {
  incident: ['new', 'triaged', 'in_progress', 'mitigated', 'resolved'],
  change_request: ['draft', 'submitted', 'scheduled', 'in_progress', 'completed'],
  inquiry: ['new', 'in_progress', 'waiting_on_requester', 'answered'],
  problem: ['new', 'investigating', 'root_cause_identified', 'known_error', 'resolved'],
  release: ['planned', 'building', 'ready', 'deploying', 'deployed'],
  request: ['new', 'triaged', 'in_progress', 'waiting_on_requester', 'fulfilled'],
} as const satisfies Record<TicketType, readonly string[]>;

export const CLOSED_STATUSES = {
  incident: ['closed', 'cancelled'],
  change_request: ['closed', 'rolled_back', 'cancelled'],
  inquiry: ['closed', 'cancelled'],
  problem: ['closed', 'cancelled'],
  release: ['closed', 'rolled_back', 'cancelled'],
  request: ['closed', 'rejected', 'cancelled'],
} as const satisfies Record<TicketType, readonly string[]>;

export const TICKET_STATUSES = {
  incident: [...OPEN_STATUSES.incident, ...CLOSED_STATUSES.incident],
  change_request: [...OPEN_STATUSES.change_request, ...CLOSED_STATUSES.change_request],
  inquiry: [...OPEN_STATUSES.inquiry, ...CLOSED_STATUSES.inquiry],
  problem: [...OPEN_STATUSES.problem, ...CLOSED_STATUSES.problem],
  release: [...OPEN_STATUSES.release, ...CLOSED_STATUSES.release],
  request: [...OPEN_STATUSES.request, ...CLOSED_STATUSES.request],
} as const satisfies Record<TicketType, readonly string[]>;

export type TicketStatus<T extends TicketType = TicketType> = (typeof TICKET_STATUSES)[T][number];

export const DEFAULT_INITIAL_STATUS = {
  incident: 'new',
  change_request: 'draft',
  inquiry: 'new',
  problem: 'new',
  release: 'planned',
  request: 'new',
} as const satisfies Record<TicketType, string>;

export const REOPEN_TARGET_STATUS = {
  incident: 'in_progress',
  change_request: 'draft',
  inquiry: 'in_progress',
  problem: 'investigating',
  release: 'planned',
  request: 'in_progress',
} as const satisfies Record<TicketType, string>;

export function isClosedStatus(ticketType: TicketType, status: string): boolean {
  return (CLOSED_STATUSES[ticketType] as readonly string[]).includes(status);
}

export function isValidStatus(ticketType: TicketType, status: string): boolean {
  return (TICKET_STATUSES[ticketType] as readonly string[]).includes(status);
}

export interface IncidentDetails {
  severity?: 'sev1' | 'sev2' | 'sev3' | 'sev4' | null;
  impact?: string | null;
  affected_service?: string | null;
  detected_at?: string | null;
  mitigated_at?: string | null;
  resolved_at?: string | null;
}

export interface ChangeRequestDetails {
  change_type?: 'standard' | 'normal' | 'emergency' | null;
  risk_level?: 'low' | 'medium' | 'high' | null;
  planned_start_at?: string | null;
  planned_end_at?: string | null;
  rollback_plan?: string | null;
}

export interface InquiryDetails {
  category?: string | null;
  channel?: 'portal' | 'email' | 'chat' | 'phone' | null;
}

export interface ProblemDetails {
  root_cause?: string | null;
  workaround?: string | null;
  affected_service?: string | null;
}

export interface ReleaseDetails {
  version_tag?: string | null;
  environment?: string | null;
  planned_release_at?: string | null;
  released_at?: string | null;
  release_notes?: string | null;
}

export interface RequestDetails {
  request_category?: string | null;
  target_system?: string | null;
  requested_due_at?: string | null;
}

export interface TicketDetailsByType {
  incident: IncidentDetails;
  change_request: ChangeRequestDetails;
  inquiry: InquiryDetails;
  problem: ProblemDetails;
  release: ReleaseDetails;
  request: RequestDetails;
}

export interface TicketRecord<T extends TicketType = TicketType> {
  id: string;
  ticket_key: string;
  ticket_type: T;
  title: string;
  description: string;
  status: TicketStatus<T>;
  priority: Priority;
  requester_id: string | null;
  requester_email: string | null;
  requester_name: string | null;
  assignee_id: string | null;
  details: TicketDetailsByType[T];
  version: number;
  is_archived: boolean;
  created_at: string;
  updated_at: string;
  closed_at: string | null;
}

export interface TicketCommentRecord {
  id: string;
  ticket_id: string;
  author_id: string;
  author_display_name?: string;
  visibility: CommentVisibility;
  body: string;
  is_archived: boolean;
  created_at: string;
  updated_at: string;
}

export interface TicketLinkRecord {
  id: string;
  source_ticket_id: string;
  target_ticket_id: string;
  link_type: LinkType;
  created_by: string;
  is_archived: boolean;
  created_at: string;
  direction?: 'outgoing' | 'incoming';
  peer_ticket_id?: string;
  peer_ticket_key?: string;
  peer_title?: string;
  peer_ticket_type?: TicketType;
  peer_status?: string;
}

export interface AuditFieldDiff {
  before: unknown;
  after: unknown;
}

export interface TicketAuditLogRecord {
  id: string;
  ticket_id: string;
  actor_id: string;
  actor_display_name?: string;
  action: string;
  diffs: Record<string, AuditFieldDiff>;
  request_id: string | null;
  created_at: string;
}

export interface UserRecord {
  id: string;
  display_name: string;
  email: string;
  role: UserRole;
  is_active: boolean;
  created_at?: string;
  updated_at: string;
}

/**
 * Full user account record returned by admin user management endpoints.
 */
export interface ManagedUserRecord {
  id: string;
  display_name: string;
  email: string;
  role: UserRole;
  is_active: boolean;
  created_at: string;
  updated_at: string;
}

/**
 * Paginated response returned by `GET /api/v1/users`.
 */
export interface UserListResponse {
  items: ManagedUserRecord[];
  total: number;
  limit: number;
  offset: number;
}

export interface CurrentUser {
  id: string;
  display_name: string;
  email: string;
  role: UserRole;
  is_active?: boolean;
}

export interface AuthSessionResponse {
  access_token: string;
  token_type: 'Bearer';
  expires_in: number;
  user: CurrentUser;
}

export interface FieldConflict {
  field: string;
  server_value: unknown;
  client_value: unknown;
}

export interface ApiErrorEnvelope {
  error: string;
  message: string;
  conflicts?: FieldConflict[];
}

/**
 * Suggested value and confidence score for a single scalar ticket field.
 */
export interface FieldSuggestion {
  /** Suggested option value (e.g., `'urgent'`). */
  value: string;
  /** Calibrated confidence score in `[0.0, 1.0]`. */
  confidence: number;
}

/**
 * Suggested value and confidence score for a type-specific `details` field.
 */
export interface DetailFieldSuggestion {
  /** Field key inside `tickets.details` (e.g., `'severity'`). */
  field: string;
  /** Suggested enum option value (e.g., `'sev1'`). */
  value: string;
  /** Calibrated confidence score in `[0.0, 1.0]`. */
  confidence: number;
}

/**
 * Suggested active candidate ticket with proposed link relationship and confidence score.
 */
export interface LinkedTicketSuggestion {
  /** UUID of the suggested active candidate ticket. */
  ticket_id: string;
  /** Human-readable ticket key of the candidate (e.g., `'CHG-000018'`). */
  ticket_key: string;
  /** Title of the candidate ticket. */
  title: string;
  /** Ticket type classification of the candidate ticket. */
  ticket_type: TicketType;
  /** Current workflow status of the candidate ticket. */
  status: string;
  /** Suggested directed link relationship from the current ticket to this candidate. */
  link_type: LinkType;
  /** Calibrated confidence score in `[0.0, 1.0]`. */
  confidence: number;
}

/**
 * Request payload for `POST /api/v1/tickets/{id}/suggestions`.
 */
export interface TicketSuggestionsRequest {
  /** Ticket classification determining which type-specific detail fields are evaluated. */
  ticket_type: TicketType;
  /** Current draft or persisted ticket title. */
  title: string;
  /** Current draft or persisted ticket description. */
  description?: string;
  /** Current ticket priority (suggestions matching this value are suppressed). */
  priority?: Priority | null;
  /** Current ticket `details` JSON object or `null` (defaults to `{}`). */
  details?: Record<string, unknown> | null;
  /** Ticket UUIDs already linked locally (excluded from candidate link suggestions). */
  existing_linked_ticket_ids?: string[];
}

/**
 * Response returned by `POST /api/v1/tickets/{id}/suggestions`.
 */
export interface TicketSuggestionsResponse {
  /** Whether Decision API suggestions are enabled on the server. */
  enabled: boolean;
  /** Suggested priority if above threshold and distinct from current priority. */
  priority?: FieldSuggestion | null;
  /** Suggested values for applicable type-specific enum fields. */
  detail_fields: DetailFieldSuggestion[];
  /** Up to 5 suggested linked tickets ordered by confidence descending then key ascending. */
  linked_tickets: LinkedTicketSuggestion[];
}
