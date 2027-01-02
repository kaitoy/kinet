/**
 * Authorization role assigned to a kinet user account.
 */
export type UserRole = 'super_admin' | 'admin' | 'operator' | 'requester';

/**
 * Roles a tenant's own users can hold (`super_admin` belongs to no tenant).
 */
export const USER_ROLES = ['admin', 'operator', 'requester'] as const;

/**
 * Human-readable display labels for each user authorization role.
 */
export const USER_ROLE_LABELS: Record<UserRole, string> = {
  super_admin: 'Super Admin',
  admin: 'Admin',
  operator: 'Operator',
  requester: 'Requester',
};

/** Supported seed-avatar visual variants (`emblem` is the default). */
export const AVATAR_STYLES = ['emblem', 'critter'] as const;

/** Seed-avatar visual variant persisted per user account. */
export type AvatarStyle = (typeof AVATAR_STYLES)[number];

/** Human-readable display labels for each {@link AvatarStyle}. */
export const AVATAR_STYLE_LABELS: Record<AvatarStyle, string> = {
  emblem: 'Kinet Emblem',
  critter: 'Kinetic Critter',
};

/**
 * Return whether the given role works in the Operator Workbench (`/ops/*`) of its own tenant.
 */
export function isWorkbenchRole(role: UserRole): boolean {
  return role === 'admin' || role === 'operator';
}

/**
 * Return whether a session may open the Operator Workbench: a workbench role, or a super admin
 * browsing a tenant.
 */
export function canOpenWorkbench(role: UserRole, tenant: TenantSummary | null): boolean {
  return isWorkbenchRole(role) || (role === 'super_admin' && tenant !== null);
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

/** Ticket classifications exposed in the Requester Portal. */
export const PORTAL_TICKET_TYPES = ['inquiry', 'request'] as const;

/** Ticket type available to requesters in `/portal/*`. */
export type PortalTicketType = (typeof PORTAL_TICKET_TYPES)[number];

export const PRIORITIES = ['urgent', 'high', 'medium', 'low'] as const;

/** Ticket priority key (runtime-customizable; seeded defaults are in {@link PRIORITIES}). */
export type Priority = string;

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

/** Ticket workflow status key (runtime-customizable per ticket type). */
export type TicketStatus<_T extends TicketType = TicketType> = string;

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
  severity?: string | null;
  impact?: string | null;
  affected_service?: string | null;
  detected_at?: string | null;
  mitigated_at?: string | null;
  resolved_at?: string | null;
  [key: string]: unknown;
}

export interface ChangeRequestDetails {
  change_type?: string | null;
  risk_level?: string | null;
  planned_start_at?: string | null;
  planned_end_at?: string | null;
  rollback_plan?: string | null;
  [key: string]: unknown;
}

export interface InquiryDetails {
  category?: string | null;
  channel?: string | null;
  [key: string]: unknown;
}

export interface ProblemDetails {
  root_cause?: string | null;
  workaround?: string | null;
  affected_service?: string | null;
  [key: string]: unknown;
}

export interface ReleaseDetails {
  version_tag?: string | null;
  environment?: string | null;
  planned_release_at?: string | null;
  released_at?: string | null;
  release_notes?: string | null;
  [key: string]: unknown;
}

export interface RequestDetails {
  request_category?: string | null;
  target_system?: string | null;
  requested_due_at?: string | null;
  [key: string]: unknown;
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
  /** Assigned operator user group, if any. */
  assignee_group_id: string | null;
  details: TicketDetailsByType[T];
  version: number;
  is_archived: boolean;
  created_at: string;
  updated_at: string;
  closed_at: string | null;
}

/**
 * Requester-safe ticket record returned by `/api/v1/portal/tickets*` endpoints.
 *
 * Omits internal operator assignment fields (`assignee_id` and `assignee_group_id`)
 * that are only exposed to workbench operators via {@link TicketRecord}.
 */
export type PortalTicketRecord<T extends PortalTicketType = PortalTicketType> = Omit<
  TicketRecord<T>,
  'assignee_id' | 'assignee_group_id'
>;

export interface TicketCommentRecord {
  id: string;
  ticket_id: string;
  author_id: string;
  author_display_name?: string;
  /** Seed-avatar variant of the author (REST responses only; synced rows resolve via the user directory). */
  author_avatar_style?: AvatarStyle;
  /** Timestamp when the author's custom avatar image was last updated (`null` when unset). */
  author_avatar_updated_at?: string | null;
  /** Whether an automation rule wrote the comment (REST responses only). */
  author_is_automation?: boolean;
  visibility: CommentVisibility;
  body: string;
  is_archived: boolean;
  created_at: string;
  updated_at: string;
}

/** Attachment metadata (never the binary payload) for a ticket or one of its comments. */
export interface TicketAttachmentRecord {
  id: string;
  ticket_id: string;
  /** Owning comment ID, or `null` for ticket-level attachments. */
  comment_id: string | null;
  uploaded_by: string;
  /** `public` attachments are visible to the requester; `internal` ones never are. */
  visibility: CommentVisibility;
  filename: string;
  content_type: string;
  size_bytes: number;
  sha256: string;
  is_archived: boolean;
  created_at: string;
}

/** Attachment feature availability included in login and refresh session responses. */
export interface AttachmentSettings {
  /** Whether object storage is configured on the server. */
  enabled: boolean;
  /** Maximum accepted file size in bytes. */
  max_bytes: number;
  /** Fixed part size in bytes used for chunked multipart uploads. */
  part_bytes: number;
  /** Maximum file size in bytes accepted by the legacy single-POST upload endpoints. */
  single_upload_max_bytes: number;
}

/** Progress snapshot returned by the multipart attachment upload session endpoints. */
export interface UploadSessionResponse {
  /** Upload session UUID (reused as the final attachment ID on completion). */
  upload_id: string;
  /** Target ticket UUID. */
  ticket_id: string;
  /** Sanitized filename stored for the attachment. */
  filename: string;
  /** Normalized MIME content type. */
  content_type: string;
  /** Total expected file size in bytes. */
  size_bytes: number;
  /** Fixed byte size required for every non-final part. */
  part_size_bytes: number;
  /** Total number of parts required to complete the upload. */
  total_parts: number;
  /** Next 1-based part number expected by the server. */
  next_part_number: number;
  /** Total bytes accepted across parts `1..next_part_number`. */
  uploaded_bytes: number;
  /** Session idle expiration timestamp (extended on every accepted part). */
  expires_at: string;
}

/** Response of the `.../download-link` endpoints: a short-lived URL that needs no bearer token. */
export interface AttachmentDownloadLink {
  url: string;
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

/** `watcher` (operator following a ticket) or `participant` (email the ticket is shared with). */
export type TicketWatcherRole = 'watcher' | 'participant';

/** Synced `ticket_watchers` row in the Operator Workbench. */
export interface TicketWatcherRecord {
  id: string;
  ticket_id: string;
  /** The watching operator (`watcher` rows only). */
  user_id: string | null;
  /** The email address the ticket is shared with (`participant` rows only). */
  email: string | null;
  role: TicketWatcherRole;
  created_at: string;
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
  /** Seed-avatar variant of the actor. */
  actor_avatar_style?: AvatarStyle;
  /** Timestamp when the actor's custom avatar image was last updated (`null` when unset). */
  actor_avatar_updated_at?: string | null;
  action: string;
  diffs: Record<string, AuditFieldDiff>;
  request_id: string | null;
  /** Automation rule that made the change, unless it is deleted. */
  automation_rule_id?: string | null;
  /** Name that this rule had at the time. */
  automation_rule_name?: string | null;
  created_at: string;
}

/** Per-request correlation and timing metadata in `{ meta, data, error }` responses. */
export interface ApiMeta {
  request_id: string;
  received_at: string;
  responded_at: string;
}

/** Structured error body in `{ meta, data, error }` responses. */
export interface ApiEnvelopeError {
  code: string;
  message: string;
  details?: unknown;
}

/** Generic `{ meta, data, error }` API response envelope modeled after `a2flow`. */
export interface ApiEnvelope<T> {
  meta: ApiMeta;
  data: T | null;
  error: ApiEnvelopeError | null;
}

/** Resolved user ID, display name, and avatar metadata returned by `POST /api/v1/users/resolve-names`. */
export interface ResolvedUserName {
  id: string;
  display_name: string;
  /** Persisted seed-avatar variant. */
  avatar_style: AvatarStyle;
  /** Timestamp when the user's custom avatar image was last updated (`null` when unset). */
  avatar_updated_at?: string | null;
  /** Whether this is the account that automation rules act as. */
  is_automation?: boolean;
}

/** Resolved ticket key and title returned by `POST /api/v1/tickets/resolve-names`. */
export interface ResolvedTicketName {
  id: string;
  ticket_key: string;
  title: string;
}

/** Operator user group used for ticket assignment. */
export interface UserGroupRecord {
  id: string;
  name: string;
  slug: string;
  description: string;
  /** Inactive groups keep existing assignments but cannot receive new ones. */
  is_active: boolean;
  /** Member user IDs (operators and admins only). */
  member_ids: string[];
  created_at: string;
  updated_at: string;
}

/** Ticket types that can require approval. */
export const APPROVAL_TICKET_TYPES = ['change_request', 'request'] as const;

/** Ticket type that can require approval. */
export type ApprovalTicketType = (typeof APPROVAL_TICKET_TYPES)[number];

/** How many approvers must approve: one, all, or a fixed number. */
export type ApprovalQuorumMode = 'any' | 'all' | 'min_count';

/** An approver's vote. */
export type ApprovalDecisionValue = 'pending' | 'approved' | 'rejected';

/** State of an approval step; `overridden` lets an emergency change pass without approval. */
export type ApprovalStatus = ApprovalDecisionValue | 'cancelled' | 'overridden';

/** Admin-defined rule that requires approval of matching tickets. */
export interface ApprovalPolicyRecord {
  id: string;
  /** Also the title of the steps it attaches. */
  name: string;
  ticket_type: ApprovalTicketType;
  /** Detail field key to expected value; every entry must match. */
  criteria: Record<string, string>;
  /** Entering this status requests approval. */
  trigger_status: string;
  /** Statuses the ticket cannot enter before approval. */
  gated_statuses: string[];
  /** Status after approval; `null` leaves the ticket in place. */
  on_approved_status: string | null;
  /** Status after rejection; `null` leaves the ticket in place. */
  on_rejected_status: string | null;
  quorum_mode: ApprovalQuorumMode;
  required_count: number;
  /** Steps run in ascending order; equal numbers run in parallel. */
  step_order: number;
  is_active: boolean;
  approver_user_ids: string[];
  approver_group_ids: string[];
  created_at: string;
  updated_at: string;
}

/** One approver's vote on a {@link TicketApprovalRecord}. */
export interface ApprovalDecisionRecord {
  id: string;
  approver_id: string;
  decision: ApprovalDecisionValue;
  comment: string | null;
  decided_at: string | null;
}

/** Approval step of a ticket with its approvers' votes. */
export interface TicketApprovalRecord {
  id: string;
  ticket_id: string;
  /** Attached by a policy, so that only admins may change it. */
  from_policy: boolean;
  step_order: number;
  title: string;
  /** Statuses the ticket cannot enter before approval. */
  gated_statuses: string[];
  /** Number of approvals the step needs. */
  required_count: number;
  status: ApprovalStatus;
  created_at: string;
  decisions: ApprovalDecisionRecord[];
}

/** Approval step assigned to a requester, with what they may know about its ticket. */
export interface PortalApprovalRecord {
  id: string;
  /** What is being approved. */
  title: string;
  status: ApprovalStatus;
  /** The caller's own vote. */
  decision: ApprovalDecisionValue;
  comment: string | null;
  decided_at: string | null;
  /** Whether the caller may vote now. */
  actionable: boolean;
  created_at: string;
  ticket_key: string;
  ticket_type: ApprovalTicketType;
  ticket_title: string;
  ticket_description: string;
  ticket_status_label: string;
  requester_name: string | null;
  /** Ticket fields that are set and visible to requesters. */
  fields: { label: string; value: string }[];
}

/** Saved list filters of a {@link TicketQueueRecord}; a subset of the workbench list filters. */
export interface TicketQueueFilter {
  ticketType?: TicketType;
  status?: string;
  priority?: string;
  /** Assignee user ID or `'unassigned'`. */
  assigneeId?: string;
  /** Assignee group ID or `'unassigned'`. */
  assigneeGroupId?: string;
}

/** Admin-defined ticket queue shown in the Operator Workbench sidebar. */
export interface TicketQueueRecord {
  id: string;
  name: string;
  description: string;
  /** Group whose members see the queue; `null` shows it to every operator. */
  group_id: string | null;
  filter_definition: TicketQueueFilter;
  /** Ascending sidebar position; ties are ordered by name. */
  display_order: number;
  /** Inactive queues are hidden from the sidebar. */
  is_active: boolean;
  created_at: string;
  updated_at: string;
}

export interface UserRecord {
  id: string;
  display_name: string;
  email: string;
  role: UserRole;
  is_active: boolean;
  /** Persisted seed-avatar variant. */
  avatar_style: AvatarStyle;
  /** Timestamp when the user's custom avatar image was last updated (`null` when unset). */
  avatar_updated_at?: string | null;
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
  /** Whether the user's current email address has been verified for outbound notification emails. */
  email_verified?: boolean;
  /** ISO-8601 UTC timestamp when the user's current email address was verified (`null` when unverified). */
  email_verified_at?: string | null;
  /** Persisted seed-avatar variant. */
  avatar_style: AvatarStyle;
  /** Timestamp when the user's custom avatar image was last updated (`null` when unset). */
  avatar_updated_at?: string | null;
  /** Whether TOTP multi-factor authentication is enabled for this user. */
  totp_enabled: boolean;
  /** Whether the user has completed TOTP authenticator enrollment. */
  totp_enrolled: boolean;
  created_at: string;
  updated_at: string;
}

/** One page of a list endpoint. */
export interface Page<T> {
  items: T[];
  /** Number of rows matching the filters, over all pages. */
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
  /** Whether the user's current email address has been verified for outbound notification emails. */
  email_verified?: boolean;
  /** ISO-8601 UTC timestamp when the user's current email address was verified (`null` when unverified). */
  email_verified_at?: string | null;
  /** Persisted seed-avatar variant of the signed-in user. */
  avatar_style: AvatarStyle;
  /** Timestamp when the signed-in user's custom avatar image was last updated (`null` when unset). */
  avatar_updated_at?: string | null;
  /** Whether TOTP multi-factor authentication is enabled for the signed-in user. */
  totp_enabled?: boolean;
  /** Whether the signed-in user has completed TOTP authenticator enrollment. */
  totp_enrolled?: boolean;
  /** Whether the signed-in user's tenant requires TOTP multi-factor authentication. */
  totp_required_by_tenant?: boolean;
}

/** Response returned by `POST /api/v1/auth/verify-email`. */
export interface VerifyEmailResponse {
  /** Always `true` once email verification succeeds. */
  email_verified: boolean;
  /** ISO-8601 UTC timestamp recorded when the address was verified. */
  email_verified_at: string;
}

/** Tenant of the current session. */
export interface TenantSummary {
  id: string;
  /** Name typed at sign-in. */
  slug: string;
  display_name: string;
}

/** Tenant as managed by super admins. */
export interface PlatformTenant extends TenantSummary {
  is_active: boolean;
  /** Whether all members of the tenant must authenticate with TOTP MFA. */
  require_mfa: boolean;
  user_count: number;
  created_at: string;
  updated_at: string;
}

/** Tenant-level security policy returned by `GET` and `PATCH /api/v1/tenant/settings`. */
export interface TenantSettings {
  /** Whether all members of the tenant must authenticate with TOTP MFA. */
  require_mfa: boolean;
  /** ISO-8601 UTC timestamp when the tenant settings were last updated. */
  updated_at: string;
}

/** User of a tenant, listed to pick whom to impersonate. */
export interface PlatformTenantUser {
  id: string;
  display_name: string;
  email: string;
  role: UserRole;
  is_active: boolean;
}

/** One entry of the impersonation history. */
export interface ImpersonationRecord {
  id: string;
  impersonator_name: string;
  target_user_id: string;
  target_name: string;
  target_email: string;
  tenant_name: string;
  started_at: string;
  /** `null` while in progress, and when the session expired without being stopped. */
  ended_at: string | null;
  in_progress: boolean;
}

/** The real super admin behind an impersonated session. */
export interface ImpersonatorSummary {
  id: string;
  display_name: string;
}

/** Supported CAPTCHA providers protecting self-service sign-up. */
export type CaptchaProvider = 'none' | 'turnstile' | 'hcaptcha' | 'recaptcha_enterprise';

/** Widget and verification mode used when {@link CaptchaProvider} is `'recaptcha_enterprise'`. */
export type RecaptchaMode = 'checkbox' | 'score';

/** Non-secret public CAPTCHA configuration embedded in `GET /api/v1/auth/login-options`. */
export interface PublicCaptchaConfig {
  /** Active CAPTCHA provider (`'turnstile'`, `'hcaptcha'`, or `'recaptcha_enterprise'`). */
  provider: Exclude<CaptchaProvider, 'none'>;
  /** Public site key passed to the browser CAPTCHA widget. */
  site_key: string;
  /** Widget mode when `provider` is `'recaptcha_enterprise'`. */
  recaptcha_mode?: RecaptchaMode | null;
}

/** Platform CAPTCHA configuration returned to super administrators (secret key is write-only). */
export interface CaptchaSettingsResponse {
  /** Active CAPTCHA provider (`'none'` disables CAPTCHA verification). */
  provider: CaptchaProvider;
  /** Public site key configured for the provider, if any. */
  site_key?: string | null;
  /** Whether an encrypted secret/API key is currently stored (plaintext is never returned). */
  secret_key_set: boolean;
  /** Google Cloud project ID used by reCAPTCHA Enterprise, if any. */
  project_id?: string | null;
  /** Widget and verification mode for reCAPTCHA Enterprise (`'checkbox'` or `'score'`). */
  recaptcha_mode: RecaptchaMode;
  /** Minimum accepted score (`0.0`–`1.0`) when `recaptcha_mode` is `'score'`. */
  min_score: number;
  /** ISO-8601 UTC timestamp when the singleton CAPTCHA settings row was last updated. */
  updated_at: string;
}

/** Partial `PATCH` request body for updating the singleton platform CAPTCHA settings. */
export interface UpdateCaptchaSettingsRequest {
  /** Optional new CAPTCHA provider. */
  provider?: CaptchaProvider | null;
  /** Optional public site key (`null` or blank string clears it). */
  site_key?: string | null;
  /** Write-only secret/API key (omitted or `""` preserves existing; `null` clears it). */
  secret_key?: string | null;
  /** Optional Google Cloud project ID (`null` or blank string clears it). */
  project_id?: string | null;
  /** Optional reCAPTCHA Enterprise mode (`'checkbox'` or `'score'`). */
  recaptcha_mode?: RecaptchaMode | null;
  /** Optional minimum score threshold (`0.0`–`1.0`) for score-based reCAPTCHA Enterprise. */
  min_score?: number | null;
}

/** What the sign-in page needs to know about the address it was opened at. */
export interface LoginOptionsResponse {
  /** Tenant named by the subdomain, whether or not it exists; `null` on the main address. */
  tenant: string | null;
  /** Whether the page may offer to create a tenant. */
  signup: boolean;
  /** Public CAPTCHA configuration when sign-up is offered and a CAPTCHA provider is active. */
  captcha?: PublicCaptchaConfig | null;
}

/** Form submitted by a visitor who wants a tenant of their own. */
export interface SignupRequest {
  /** Display name of the new tenant; its sign-in name is derived from this. */
  organization_name: string;
  /** Name of the tenant's first admin, who chooses a password from the emailed link. */
  display_name: string;
  email: string;
  /** Optional CAPTCHA verification token required when a CAPTCHA provider is active. */
  captcha_token?: string;
}

/** Mode of a pending TOTP challenge returned by `POST /api/v1/auth/login`. */
export type TotpChallengeMode = 'enroll' | 'verify';

/** Pending TOTP enrollment or verification challenge returned by `POST /api/v1/auth/login`. */
export interface TotpChallengeResponse {
  /** Always `true` when step 2 (`POST /api/v1/auth/login/totp`) is required. */
  totp_required: true;
  /** Whether the user must enroll a new authenticator (`'enroll'`) or verify an existing one (`'verify'`). */
  mode: TotpChallengeMode;
  /** Provisioning URI for authenticator apps when `mode` is `'enroll'`. */
  otpauth_uri?: string | null;
  /** Base32 TOTP secret for manual entry when `mode` is `'enroll'`. */
  secret?: string | null;
  /** Seconds until the pending challenge cookie expires. */
  expires_in: number;
}

/** Untagged response returned by `POST /api/v1/auth/login`. */
export type LoginApiResponse = AuthSessionResponse | TotpChallengeResponse;

export interface AuthSessionResponse {
  access_token: string;
  token_type: 'Bearer';
  expires_in: number;
  /** The effective user: the impersonated one while an impersonation is active. */
  user: CurrentUser;
  /** The user's tenant, or the one a super admin is browsing read-only. */
  tenant?: TenantSummary | null;
  /** Origin of the tenant's own subdomain address, or `null` when none applies. */
  tenant_url?: string | null;
  /** The super admin acting as `user`, if any. */
  impersonated_by?: ImpersonatorSummary | null;
  /** Attachment availability and size limit configured on the server. */
  attachments: AttachmentSettings;
}

export interface FieldConflict {
  field: string;
  server_value: unknown;
  client_value: unknown;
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

/** Scope determining whether a ticket field applies globally or to one ticket type. */
export type FieldScope = 'global' | TicketType;

/** Supported input and value types for customizable ticket fields. */
export type FieldKind =
  | 'text'
  | 'textarea'
  | 'select'
  | 'multi_select'
  | 'number'
  | 'datetime'
  | 'boolean';

/** Supported field kinds array for forms and validation. */
export const FIELD_KINDS = [
  'text',
  'textarea',
  'select',
  'multi_select',
  'number',
  'datetime',
  'boolean',
] as const satisfies readonly FieldKind[];

/** Human-readable display labels for each {@link FieldKind}. */
export const FIELD_KIND_LABELS: Record<FieldKind, string> = {
  text: 'Text',
  textarea: 'Long Text',
  select: 'Single Select',
  multi_select: 'Multi Select',
  number: 'Number',
  datetime: 'Date / Time',
  boolean: 'Boolean (Yes / No)',
};

/** Storage backing target for a ticket field definition. */
export type StorageKind = 'status' | 'priority' | 'detail';

/** Selectable option belonging to a `select` or `multi_select` field definition. */
export interface TicketFieldOption {
  id: string;
  field_definition_id: string;
  option_key: string;
  label: string;
  description: string | null;
  display_order: number;
  is_active: boolean;
  is_closed: boolean;
  is_initial: boolean;
  is_reopen_target: boolean;
  created_at?: string;
  updated_at?: string;
}

/** Field definition enriched with its ordered selectable options. */
export interface TicketFieldDefinition {
  id: string;
  field_key: string;
  label: string;
  scope: FieldScope;
  field_kind: FieldKind;
  storage_kind: StorageKind;
  is_system: boolean;
  is_required: boolean;
  default_value: unknown;
  placeholder: string | null;
  display_order: number;
  requester_visible: boolean;
  is_active: boolean;
  created_at?: string;
  updated_at?: string;
  options: TicketFieldOption[];
}

/** Bundle of ticket field definitions and options returned by `/api/v1/schema` or local SQLite. */
export interface TicketSchemaBundle {
  fields: TicketFieldDefinition[];
}

/** Audit log entry returned by `GET /api/v1/schema/audit-logs`. */
export interface SchemaAuditLogRecord {
  id: string;
  actor_id: string;
  actor_display_name: string;
  entity_type: 'field_definition' | 'field_option' | string;
  entity_id: string;
  action: string;
  diffs: Record<string, unknown>;
  request_id: string | null;
  created_at: string;
}

/** Supported unified in-app and outbound email notification event types in canonical order. */
export const NOTIFICATION_TYPES = [
  'ticket_created',
  'ticket_assigned',
  'ticket_group_assigned',
  'ticket_status_changed',
  'public_comment_added',
  'internal_comment_added',
  'priority_escalated',
  'approval_requested',
  'approval_decided',
  'automation_alert',
] as const;

/** Event category describing why a system notification was emitted. */
export type NotificationType = (typeof NOTIFICATION_TYPES)[number];

/** Transport security mode used when connecting to the configured SMTP relay. */
export type SmtpSecurity = 'none' | 'starttls' | 'ssl';

/** Public representation of the singleton SMTP configuration returned to administrators. */
export interface SmtpSettingsResponse {
  /** Master switch enabling outbound email delivery and outbox enqueueing. */
  enabled: boolean;
  /** Configured SMTP relay hostname or IP address, if any. */
  host?: string | null;
  /** Configured SMTP relay TCP port (`1..=65535`). */
  port: number;
  /** Configured transport security mode. */
  security: SmtpSecurity;
  /** Optional SMTP AUTH username. */
  username?: string | null;
  /** Whether an encrypted SMTP AUTH password is currently stored (plaintext is never returned). */
  password_set: boolean;
  /** Sender email address used in the `From` header. */
  from_email?: string | null;
  /** Optional sender display name used in the `From` header. */
  from_name?: string | null;
  /** Whether `APP_BASE_URL` is configured on the server for deep links in notification emails. */
  app_base_url_configured: boolean;
  /** ISO-8601 UTC timestamp when the singleton SMTP settings row was last updated. */
  updated_at: string;
}

/** Partial `PATCH` request body for updating the singleton SMTP settings. */
export interface UpdateSmtpSettingsRequest {
  /** Optional new master enabled flag. */
  enabled?: boolean | null;
  /** Optional SMTP relay hostname (`null` or blank string clears it). */
  host?: string | null;
  /** Optional SMTP relay TCP port (`1..=65535`). */
  port?: number | null;
  /** Optional transport security mode. */
  security?: SmtpSecurity | null;
  /** Optional SMTP AUTH username (`null` or blank string clears it). */
  username?: string | null;
  /** Write-only SMTP AUTH password (omitted or `""` preserves existing; `null` clears it). */
  password?: string | null;
  /** Optional sender email address (`null` or blank string clears it). */
  from_email?: string | null;
  /** Optional sender display name (`null` or blank string clears it). */
  from_name?: string | null;
}

/** Response body returned after sending a self-addressed SMTP test email. */
export interface SendTestEmailResponse {
  /** Email address of the signed-in administrator that received the test message. */
  sent_to: string;
}

/** Email delivery preference for a single notification event type. */
export interface NotificationPreferenceItem {
  /** Notification event type governed by this preference. */
  notification_type: NotificationType;
  /** Whether outbound email notifications are enabled for this event type. */
  email_enabled: boolean;
}

/** Response returned by `GET` and `PATCH /api/v1/notifications/preferences`. */
export interface NotificationPreferencesResponse {
  /** Whether SMTP email delivery is currently enabled globally for this deployment. */
  email_delivery_enabled: boolean;
  /** Role-allowed notification preferences in canonical order (absent rows default to `true`). */
  items: NotificationPreferenceItem[];
}

/** Delivery lifecycle state of a row in `notification_outbox`. */
export type OutboxStatus = 'pending' | 'sending' | 'sent' | 'failed';

/** Serialized row from `notification_outbox` returned to administrators. */
export interface NotificationOutboxRecord {
  /** Unique identifier of the outbox entry. */
  id: string;
  /** Outbound delivery channel (currently `"email"`). */
  channel: string;
  /** Related in-app notification UUID, if it still exists. */
  notification_id?: string | null;
  /** Related ticket UUID, if it still exists. */
  ticket_id?: string | null;
  /** Recipient user account UUID, if it still exists. */
  recipient_user_id?: string | null;
  /** Event category associated with this outbound message. */
  notification_type: NotificationType;
  /** Target recipient address frozen at enqueue time. */
  recipient: string;
  /** Rendered message subject line, if applicable to the channel. */
  subject?: string | null;
  /** Frozen channel-specific delivery payload (body, threading headers, deep link). */
  payload: Record<string, unknown>;
  /** Current delivery lifecycle state. */
  status: OutboxStatus;
  /** Number of delivery attempts executed so far. */
  attempts: number;
  /** Maximum attempts permitted before becoming a dead letter (`failed`). */
  max_attempts: number;
  /** Earliest ISO-8601 UTC timestamp at which the worker may attempt delivery again. */
  next_attempt_at: string;
  /** Lease expiry ISO-8601 UTC timestamp while in `sending` state. */
  lease_expires_at?: string | null;
  /** Truncated last error message recorded for failed or retried attempts. */
  last_error?: string | null;
  /** ISO-8601 UTC timestamp when the message was successfully delivered. */
  sent_at?: string | null;
  /** ISO-8601 UTC timestamp when the outbox row was enqueued. */
  created_at: string;
  /** ISO-8601 UTC timestamp when the outbox row was last modified. */
  updated_at: string;
}

/** Paginated list of outbox entries accompanied by global per-status counts. */
export interface NotificationOutboxListResponse {
  /** Page of outbox entries matching the active filter and sort parameters. */
  items: NotificationOutboxRecord[];
  /** Total number of entries matching the active filter parameters. */
  total: number;
  /** Global count of `pending` outbox entries across all rows. */
  pending_count: number;
  /** Global count of `sending` outbox entries across all rows. */
  sending_count: number;
  /** Global count of `sent` outbox entries across all rows. */
  sent_count: number;
  /** Global count of `failed` (dead-letter) outbox entries across all rows. */
  failed_count: number;
  /** Maximum number of items requested for this page. */
  limit: number;
  /** Zero-based pagination offset. */
  offset: number;
}

/** Structured metadata attached to a {@link NotificationRecord}. */
export interface NotificationPayload {
  /** Human-readable ticket key (e.g., `'INC-000001'`). */
  ticket_key?: string;
  /** Classification of the referenced ticket. */
  ticket_type?: TicketType;
  /** Title of the referenced ticket. */
  ticket_title?: string;
  /** Assigned operator group UUID, when applicable. */
  group_id?: string;
  /** Assigned operator group display name, when applicable. */
  group_name?: string;
  /** Previous workflow status key for status-change notifications. */
  from_status?: string;
  /** New workflow status key for status-change notifications. */
  to_status?: string;
  /** Human-readable label for {@link from_status}, when provided. */
  from_status_label?: string;
  /** Human-readable label for {@link to_status}, when provided. */
  to_status_label?: string;
  [key: string]: unknown;
}

/** System notification record returned by `/api/v1/notifications`. */
export interface NotificationRecord {
  /** Unique notification identifier (UUIDv7). */
  id: string;
  /** Identifier of the ticket associated with this notification. */
  ticket_id: string;
  /** Web app path the notification leads to for the recipient's role. */
  path: string;
  /** Identifier of the user who triggered the notification, if any. */
  actor_id: string | null;
  /** Event category describing why this notification was emitted. */
  notification_type: NotificationType;
  /** Short human-readable summary shown as the notification heading. */
  title: string;
  /** Optional secondary detail line. */
  body: string | null;
  /** Structured metadata describing the ticket, group, or status transition. */
  payload: NotificationPayload;
  /** Whether the recipient has marked this notification as read. */
  read: boolean;
  /** ISO-8601 UTC timestamp when the notification was created. */
  created_at: string;
}

/** Paginated notification list and unread count returned by `GET /api/v1/notifications`. */
export interface NotificationListResponse {
  /** Page of notifications matching the active query. */
  items: NotificationRecord[];
  /** Total number of notifications matching the active filter. */
  total: number;
  /** Total number of unread notifications for the authenticated user. */
  unread_count: number;
  /** Effective page size limit. */
  limit: number;
  /** Effective zero-based pagination offset. */
  offset: number;
}

/** Response returned by `POST /api/v1/notifications/read-all`. */
export interface MarkAllReadResponse {
  /** Number of notifications transitioned from unread to read. */
  updated_count: number;
}

/** App asking for access, returned by `GET /api/v1/oauth/authorization`. */
export interface AuthorizationPreview {
  /** Name the app gives itself. */
  client_name: string;
  /** Host that vouches for the app. */
  client_host: string;
  /** Host the browser returns to. */
  redirect_host: string;
  /** Whether that is the user's own computer. */
  redirect_is_local: boolean;
}

/** App that may act as the user, returned by `GET /api/v1/oauth/connections`. */
export interface OauthConnection {
  id: string;
  /** Name the app gave itself when the user connected it. */
  client_name: string;
  /** ISO-8601 UTC timestamp of the consent. */
  created_at: string;
  /** ISO-8601 UTC timestamp when the app last obtained tokens. */
  last_used_at: string;
}
