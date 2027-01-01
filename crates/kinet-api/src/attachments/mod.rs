//! Ticket and comment file attachments backed by S3-compatible object storage.
//!
//! Binary payloads are streamed through `kinet-api` (no presigned URLs) so every download is
//! RBAC-checked on a single origin; only metadata lives in PostgreSQL and syncs via PowerSync.

pub mod gc;
pub mod hash;
/// Bounded per-session, per-user, per-tenant, and global upload concurrency limiter.
pub mod limiter;
/// Chunked multipart attachment upload endpoints for operators and requesters.
pub mod multipart;

pub use limiter::{UploadConcurrencyLimiter, UploadPermit};

use std::sync::Arc;
use std::time::Duration;

use axum::body::Body;
use axum::extract::{DefaultBodyLimit, Multipart, Path, Query, RawQuery, State};
use axum::http::{header, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post, put};
use axum::{Extension, Router};
use bytes::Bytes;
use chrono::{DateTime, Utc};
use object_store::aws::AmazonS3Builder;
use object_store::multipart::MultipartStore;
use object_store::path::Path as StorePath;
use object_store::{ObjectStore, ObjectStoreExt, PutPayload};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use sqlx::PgPool;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::auth::{OperatorReader, OperatorUser, RequesterUser};
use crate::config::StorageConfig;
use crate::domain::comment::CommentVisibility;
use crate::error::{ApiError, ErrorResponse};
use crate::portal::routes::{ensure_portal_ticket, portal_access_predicate};
use crate::query::{fetch_page, ColumnKind, ListColumn, Page, PageParams};
use crate::response::{ApiOk, ApiResponse, RequestContext};
use crate::tickets::search::ensure_ticket_exists;
use crate::AppState;

/// Metadata columns returned to clients (`storage_key` stays server-side).
pub(crate) const ATTACHMENT_COLUMNS: &str = "id, ticket_id, comment_id, uploaded_by, visibility, \
     filename, content_type, size_bytes, sha256, is_archived, created_at";

/// Attachment fields clients can filter and sort by.
const ATTACHMENT_LIST: &[ListColumn] = &[
    ListColumn::new("id", "id", ColumnKind::Uuid),
    ListColumn::new("comment_id", "comment_id", ColumnKind::Uuid),
    // False for ticket-level files, and for files whose comment has not been synced yet.
    ListColumn::new(
        "on_comment",
        "EXISTS (SELECT 1 FROM ticket_comments oc WHERE oc.id = ticket_attachments.comment_id)",
        ColumnKind::Bool,
    ),
    ListColumn::new("uploaded_by", "uploaded_by", ColumnKind::Uuid),
    ListColumn::new(
        "visibility",
        "visibility",
        ColumnKind::Enum(&["public", "internal"]),
    ),
    ListColumn::new("filename", "filename", ColumnKind::Text).sorted_by("lower(filename)"),
    ListColumn::new("content_type", "content_type", ColumnKind::Text),
    ListColumn::new("size_bytes", "size_bytes", ColumnKind::Int),
    ListColumn::new("created_at", "created_at", ColumnKind::Timestamp),
];

/// Requester-visible attachments: `public`, and not tied to an `internal` comment. The second
/// clause also covers files uploaded while their comment was still in the PowerSync queue.
const REQUESTER_VISIBLE_FILTER: &str = "visibility = 'public' AND NOT EXISTS (
    SELECT 1 FROM ticket_comments c
    WHERE c.id = ticket_attachments.comment_id AND c.visibility = 'internal'
)";

/// Allowance for multipart boundaries and the non-file form fields on top of the file limit.
const MULTIPART_OVERHEAD_BYTES: u64 = 64 * 1024;

/// Maximum time to wait for a global attachment upload concurrency permit.
const UPLOAD_PERMIT_TIMEOUT: Duration = Duration::from_secs(30);

/// Object store supporting both single-object operations and multipart uploads.
pub trait AttachmentStore: ObjectStore + MultipartStore {}

impl<T: ObjectStore + MultipartStore + ?Sized> AttachmentStore for T {}

/// Raster image types served `inline` (for thumbnails); everything else downloads as a file.
const INLINE_IMAGE_TYPES: &[&str] = &["image/png", "image/jpeg", "image/gif", "image/webp"];

/// Active-content and executable MIME types that are never accepted.
const BLOCKED_CONTENT_TYPES: &[&str] = &[
    "text/html",
    "application/xhtml+xml",
    "image/svg+xml",
    "text/javascript",
    "application/javascript",
    "application/ecmascript",
    "text/ecmascript",
    "text/vbscript",
    "application/x-msdownload",
    "application/x-msdos-program",
    "application/x-msi",
    "application/x-bat",
    "application/x-ms-shortcut",
    "application/x-sh",
    "application/x-csh",
    "application/x-executable",
    "application/java-archive",
    "application/x-java-jnlp-file",
    "application/x-httpd-php",
    "application/hta",
];

/// File extensions that are never accepted, regardless of the declared MIME type.
const BLOCKED_EXTENSIONS: &[&str] = &[
    "html",
    "htm",
    "xhtml",
    "shtml",
    "svg",
    "svgz",
    "js",
    "mjs",
    "cjs",
    "php",
    "exe",
    "dll",
    "com",
    "bat",
    "cmd",
    "msi",
    "msp",
    "mst",
    "scr",
    "pif",
    "cpl",
    "lnk",
    "scf",
    "gadget",
    "reg",
    "inf",
    "url",
    "appref-ms",
    "chm",
    "hta",
    "ps1",
    "psm1",
    "psd1",
    "ps1xml",
    "vbs",
    "vbe",
    "vb",
    "vba",
    "wsf",
    "wsh",
    "jse",
    "sh",
    "bash",
    "zsh",
    "csh",
    "ksh",
    "command",
    "action",
    "workflow",
    "jar",
    "jnlp",
    "iso",
    "img",
    "vhd",
    "vhdx",
];

/// Attachment metadata record returned by upload, detail, and portal endpoints.
#[derive(Debug, Clone, Serialize, sqlx::FromRow, ToSchema)]
pub struct TicketAttachmentRecord {
    pub id: Uuid,
    pub ticket_id: Uuid,
    /// Comment this file belongs to (`None` for ticket-level attachments).
    pub comment_id: Option<Uuid>,
    pub uploaded_by: Uuid,
    /// `public` (visible to the requester) or `internal`; immutable after upload.
    pub visibility: String,
    pub filename: String,
    pub content_type: String,
    pub size_bytes: i64,
    /// Lowercase hex SHA-256 digest of the stored bytes.
    pub sha256: String,
    pub is_archived: bool,
    pub created_at: DateTime<Utc>,
}

/// Attachment feature availability included in every login and refresh session response.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct AttachmentSettings {
    /// Whether object storage is configured and attachments can be uploaded.
    pub enabled: bool,
    /// Maximum accepted file size in bytes.
    pub max_bytes: u64,
    /// Fixed part size in bytes used for chunked multipart uploads.
    pub part_bytes: u64,
    /// Maximum file size in bytes accepted by the legacy single-POST upload endpoints.
    pub single_upload_max_bytes: u64,
}

impl AttachmentSettings {
    /// Derive the client-facing attachment settings from the running server state.
    pub fn from_state(state: &AppState) -> Self {
        Self {
            enabled: state.storage.is_some(),
            max_bytes: state.config.attachment_max_bytes,
            part_bytes: state.config.attachment_part_bytes,
            single_upload_max_bytes: state
                .config
                .attachment_max_bytes
                .min(state.config.attachment_part_bytes),
        }
    }
}

/// `multipart/form-data` fields accepted by the attachment upload endpoints (OpenAPI only).
#[derive(Debug, ToSchema)]
#[allow(dead_code)]
pub struct AttachmentUploadForm {
    /// `public` or `internal` (operator endpoint only; portal uploads are always `public`).
    visibility: Option<String>,
    /// Optional comment UUID the file belongs to (operator endpoint only).
    comment_id: Option<Uuid>,
    /// The file to upload.
    #[schema(value_type = String, format = Binary)]
    file: String,
}

/// Same-origin URL that downloads one attachment without an `Authorization` header.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct AttachmentDownloadLink {
    /// Relative URL (`/api/v1/attachments/download?token=...`), short-lived.
    pub url: String,
}

/// Query string of the token download endpoint.
#[derive(Debug, Deserialize, utoipa::IntoParams)]
pub struct DownloadTokenQuery {
    /// Token from a `download-link` endpoint.
    token: String,
}

/// Query string of the token upload endpoint.
#[derive(Debug, Deserialize, utoipa::IntoParams)]
pub struct UploadTokenQuery {
    /// Token from the upload URL that the MCP tool `upload_attachment` returned.
    token: String,
}

#[derive(Debug, sqlx::FromRow)]
struct StoredAttachment {
    #[sqlx(flatten)]
    record: TicketAttachmentRecord,
    storage_key: String,
}

struct UploadForm {
    visibility: Option<String>,
    comment_id: Option<Uuid>,
    filename: String,
    content_type: String,
    payload: PutPayload,
    size_bytes: i64,
    sha256: String,
}

/// Build the router for operator and portal attachment upload, download, and removal endpoints.
pub fn router(max_bytes: u64, part_bytes: u64) -> Router<AppState> {
    let single_upload_max_bytes = max_bytes.min(part_bytes);
    let single_body_limit =
        usize::try_from(single_upload_max_bytes.saturating_add(MULTIPART_OVERHEAD_BYTES))
            .unwrap_or(usize::MAX);
    let part_body_limit = usize::try_from(part_bytes).unwrap_or(usize::MAX);

    let single_upload_routes = Router::new()
        .route(
            "/api/v1/tickets/{id}/attachments",
            get(list_attachments).post(upload_ticket_attachment),
        )
        .route(
            "/api/v1/portal/tickets/{id}/attachments",
            get(portal_list_attachments).post(portal_upload_attachment),
        )
        .layer(DefaultBodyLimit::max(single_body_limit));

    let part_upload_routes = Router::new()
        .route(
            "/api/v1/attachments/uploads/{upload_id}/parts/{part_number}",
            put(multipart::upload_part),
        )
        .route(
            "/api/v1/portal/attachments/uploads/{upload_id}/parts/{part_number}",
            put(multipart::portal_upload_part),
        )
        .layer(DefaultBodyLimit::max(part_body_limit));

    let standard_routes = Router::new()
        .route("/api/v1/attachments/{id}", delete(delete_attachment))
        .route(
            "/api/v1/attachments/{id}/download",
            get(download_attachment),
        )
        .route(
            "/api/v1/attachments/{id}/download-link",
            post(attachment_download_link),
        )
        .route(
            "/api/v1/attachments/download",
            get(download_attachment_with_token),
        )
        .route(
            "/api/v1/attachments/upload",
            put(multipart::upload_with_token),
        )
        .route(
            "/api/v1/portal/tickets/{id}/attachments/{attachment_id}/download",
            get(portal_download_attachment),
        )
        .route(
            "/api/v1/portal/tickets/{id}/attachments/{attachment_id}/download-link",
            post(portal_attachment_download_link),
        )
        .route(
            "/api/v1/tickets/{id}/attachments/uploads",
            post(multipart::create_upload_session),
        )
        .route(
            "/api/v1/attachments/uploads/{upload_id}",
            get(multipart::get_upload_session).delete(multipart::abort_upload_session),
        )
        .route(
            "/api/v1/attachments/uploads/{upload_id}/complete",
            post(multipart::complete_upload_session),
        )
        .route(
            "/api/v1/portal/tickets/{id}/attachments/uploads",
            post(multipart::portal_create_upload_session),
        )
        .route(
            "/api/v1/portal/attachments/uploads/{upload_id}",
            get(multipart::portal_get_upload_session)
                .delete(multipart::portal_abort_upload_session),
        )
        .route(
            "/api/v1/portal/attachments/uploads/{upload_id}/complete",
            post(multipart::portal_complete_upload_session),
        );

    Router::new()
        .merge(single_upload_routes)
        .merge(part_upload_routes)
        .merge(standard_routes)
}

/// Build an S3-compatible object store (AWS S3, MinIO, Cloudflare R2, ...) from configuration.
///
/// Credentials not set in `StorageConfig` fall back to the standard `AWS_*` environment
/// variables and instance metadata.
pub fn build_object_store(cfg: &StorageConfig) -> anyhow::Result<Arc<dyn AttachmentStore>> {
    let mut builder = AmazonS3Builder::from_env()
        .with_bucket_name(&cfg.bucket)
        .with_region(&cfg.region);
    if let Some(endpoint) = &cfg.endpoint {
        builder = builder
            .with_endpoint(endpoint)
            .with_allow_http(endpoint.starts_with("http://"));
    }
    if let Some(key) = &cfg.access_key_id {
        builder = builder.with_access_key_id(key);
    }
    if let Some(secret) = &cfg.secret_access_key {
        builder = builder.with_secret_access_key(secret);
    }
    Ok(Arc::new(builder.build()?))
}

/// One page of a ticket's attachments, only the requester-visible ones if `public_only`. The
/// caller checks access to the ticket.
async fn fetch_ticket_attachments(
    pool: &PgPool,
    raw_query: Option<&str>,
    tenant_id: Uuid,
    ticket_id: Uuid,
    public_only: bool,
) -> Result<Page<TicketAttachmentRecord>, ApiError> {
    fetch_page(
        pool,
        raw_query,
        ATTACHMENT_LIST,
        "created_at",
        ATTACHMENT_COLUMNS,
        |qb| {
            qb.push(" FROM ticket_attachments WHERE ticket_id = ");
            qb.push_bind(ticket_id);
            qb.push(" AND tenant_id = ").push_bind(tenant_id);
            if public_only {
                qb.push(" AND ").push(REQUESTER_VISIBLE_FILTER);
            }
        },
    )
    .await
}

/// List the attachments of a ticket and its comments, oldest first by default.
#[utoipa::path(
    get,
    path = "/api/v1/tickets/{id}/attachments",
    operation_id = "attachments_list",
    tag = "attachments",
    security(("bearer_auth" = [])),
    params(
        ("id" = Uuid, Path, description = "Ticket UUID"),
        PageParams,
    ),
    responses(
        (status = 200, description = "Public and internal attachments of the ticket and its comments", body = ApiResponse<Page<TicketAttachmentRecord>>),
        (status = 400, description = "Invalid query parameter", body = ErrorResponse),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
        (status = 403, description = "Operator role required", body = ErrorResponse),
        (status = 404, description = "Ticket not found", body = ErrorResponse),
    )
)]
pub async fn list_attachments(
    State(state): State<AppState>,
    OperatorUser(operator): OperatorUser,
    Path(ticket_id): Path<Uuid>,
    RawQuery(raw_query): RawQuery,
) -> Result<ApiOk<Page<TicketAttachmentRecord>>, ApiError> {
    ensure_ticket_exists(&state.pool, operator.tenant_id, ticket_id).await?;
    fetch_ticket_attachments(
        &state.pool,
        raw_query.as_deref(),
        operator.tenant_id,
        ticket_id,
        false,
    )
    .await
    .map(ApiOk)
}

/// List the requester-visible attachments of a portal ticket, oldest first by default.
#[utoipa::path(
    get,
    path = "/api/v1/portal/tickets/{id}/attachments",
    operation_id = "portal_list_attachments",
    tag = "portal",
    security(("bearer_auth" = [])),
    params(
        ("id" = Uuid, Path, description = "Ticket UUID"),
        PageParams,
    ),
    responses(
        (status = 200, description = "Requester-visible attachments only", body = ApiResponse<Page<TicketAttachmentRecord>>),
        (status = 400, description = "Invalid query parameter", body = ErrorResponse),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
        (status = 403, description = "Requester role required", body = ErrorResponse),
        (status = 404, description = "Ticket not found or not accessible to the requester", body = ErrorResponse),
    )
)]
pub async fn portal_list_attachments(
    State(state): State<AppState>,
    RequesterUser(requester): RequesterUser,
    Path(ticket_id): Path<Uuid>,
    RawQuery(raw_query): RawQuery,
) -> Result<ApiOk<Page<TicketAttachmentRecord>>, ApiError> {
    ensure_portal_ticket(&state.pool, ticket_id, requester.user_id).await?;
    fetch_ticket_attachments(
        &state.pool,
        raw_query.as_deref(),
        requester.tenant_id,
        ticket_id,
        true,
    )
    .await
    .map(ApiOk)
}

/// Acquire scoped (session, user, tenant) and global attachment upload concurrency permits,
/// waiting up to 30 seconds in total for user, tenant, and global capacity.
pub async fn acquire_upload_permit(
    state: &AppState,
    tenant_id: Uuid,
    user_id: Uuid,
    session_id: Option<Uuid>,
) -> Result<UploadPermit, ApiError> {
    state
        .upload_limiter
        .acquire(tenant_id, user_id, session_id, UPLOAD_PERMIT_TIMEOUT)
        .await
}

/// Enforce the per-tenant stored attachment byte quota and (when creating a multipart session)
/// the per-user active open upload session limit.
///
/// When `lock_tenant` is `true`, acquires a per-tenant PostgreSQL transaction-scoped advisory
/// lock (`pg_advisory_xact_lock`) so concurrent uploads cannot race past the quota.
pub(super) async fn check_attachment_quota(
    conn: &mut sqlx::PgConnection,
    tenant_id: Uuid,
    additional_bytes: u64,
    max_tenant_bytes: u64,
    open_session_limit: Option<(Uuid, i64)>,
    lock_tenant: bool,
) -> Result<(), ApiError> {
    if lock_tenant {
        sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended('attachment_quota:' || $1, 0))")
            .bind(tenant_id.to_string())
            .execute(&mut *conn)
            .await?;
    }

    if let Some((user_id, max_open_sessions)) = open_session_limit {
        let open_sessions: i64 = sqlx::query_scalar(
            "SELECT COUNT(*)::BIGINT
             FROM attachment_upload_sessions
             WHERE tenant_id = $1
               AND uploaded_by = $2
               AND expires_at > NOW()",
        )
        .bind(tenant_id)
        .bind(user_id)
        .fetch_one(&mut *conn)
        .await?;
        if open_sessions >= max_open_sessions {
            return Err(ApiError::TooManyRequests(format!(
                "too many open attachment upload sessions (maximum {max_open_sessions} per user)"
            )));
        }
    }

    let (stored_bytes, pending_bytes): (i64, i64) = sqlx::query_as(
        "SELECT
             (SELECT COALESCE(SUM(size_bytes), 0)::BIGINT
              FROM ticket_attachments
              WHERE tenant_id = $1) AS stored_bytes,
             (SELECT COALESCE(SUM(expected_size_bytes), 0)::BIGINT
              FROM attachment_upload_sessions
              WHERE tenant_id = $1
                AND expires_at > NOW()) AS pending_bytes",
    )
    .bind(tenant_id)
    .fetch_one(&mut *conn)
    .await?;

    let used_bytes = u64::try_from(stored_bytes)
        .unwrap_or(0)
        .saturating_add(u64::try_from(pending_bytes).unwrap_or(0));
    let projected_bytes = used_bytes.saturating_add(additional_bytes);
    if projected_bytes > max_tenant_bytes {
        return Err(ApiError::PayloadTooLarge(format!(
            "tenant attachment storage quota of {max_tenant_bytes} bytes would be exceeded"
        )));
    }

    Ok(())
}

/// Upload a `public` or `internal` file to a ticket (or one of its comments) as an operator.
#[utoipa::path(
    post,
    path = "/api/v1/tickets/{id}/attachments",
    operation_id = "attachments_upload",
    tag = "attachments",
    security(("bearer_auth" = [])),
    params(("id" = Uuid, Path, description = "Ticket UUID")),
    request_body(content = AttachmentUploadForm, content_type = "multipart/form-data"),
    responses(
        (status = 201, description = "Stored attachment metadata", body = ApiResponse<TicketAttachmentRecord>),
        (status = 400, description = "Validation error or blocked file type", body = ErrorResponse),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
        (status = 403, description = "Operator role required", body = ErrorResponse),
        (status = 404, description = "Ticket not found", body = ErrorResponse),
        (status = 413, description = "File exceeds the size limit", body = ErrorResponse),
        (status = 503, description = "Attachment storage is not configured", body = ErrorResponse),
    )
)]
pub async fn upload_ticket_attachment(
    State(state): State<AppState>,
    OperatorUser(operator): OperatorUser,
    Path(ticket_id): Path<Uuid>,
    Extension(ctx): Extension<RequestContext>,
    multipart: Multipart,
) -> Result<impl IntoResponse, ApiError> {
    let store = storage(&state)?;
    // Verify the ticket exists in the caller's tenant before taking an upload permit or reading the body.
    ensure_ticket_exists(&state.pool, operator.tenant_id, ticket_id).await?;
    let _permit = acquire_upload_permit(&state, operator.tenant_id, operator.user_id, None).await?;
    let single_upload_max_bytes = state
        .config
        .attachment_max_bytes
        .min(state.config.attachment_part_bytes);
    let form = read_upload_form(
        multipart,
        single_upload_max_bytes,
        state.config.attachment_upload_idle_timeout,
        state.config.attachment_upload_total_timeout,
    )
    .await?;
    let visibility = CommentVisibility::parse(
        form.visibility
            .as_deref()
            .map(str::trim)
            .ok_or_else(|| ApiError::Validation("'visibility' is required".to_string()))?,
    )?;

    validate_operator_target(
        &state.pool,
        operator.tenant_id,
        ticket_id,
        form.comment_id,
        visibility,
    )
    .await?;

    let record = store_attachment(
        &state.pool,
        store,
        operator.tenant_id,
        state.config.tenant_max_attachment_bytes,
        ticket_id,
        operator.user_id,
        visibility,
        form,
        &ctx.request_id,
    )
    .await?;
    Ok((StatusCode::CREATED, ApiOk(record)))
}

/// Upload a `public` file to the authenticated requester's own open `inquiry` / `request` ticket.
#[utoipa::path(
    post,
    path = "/api/v1/portal/tickets/{id}/attachments",
    operation_id = "portal_upload_attachment",
    tag = "portal",
    security(("bearer_auth" = [])),
    params(("id" = Uuid, Path, description = "Ticket UUID")),
    request_body(content = AttachmentUploadForm, content_type = "multipart/form-data"),
    responses(
        (status = 201, description = "Stored public attachment metadata", body = ApiResponse<TicketAttachmentRecord>),
        (status = 400, description = "Validation error, blocked file type, or closed ticket", body = ErrorResponse),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
        (status = 403, description = "Requester role required", body = ErrorResponse),
        (status = 404, description = "Ticket not found or not owned by requester", body = ErrorResponse),
        (status = 413, description = "File exceeds the size limit", body = ErrorResponse),
        (status = 503, description = "Attachment storage is not configured", body = ErrorResponse),
    )
)]
pub async fn portal_upload_attachment(
    State(state): State<AppState>,
    RequesterUser(requester): RequesterUser,
    Path(ticket_id): Path<Uuid>,
    Extension(ctx): Extension<RequestContext>,
    multipart: Multipart,
) -> Result<impl IntoResponse, ApiError> {
    let store = storage(&state)?;
    // Verify requester access and open status before taking an upload permit or reading the body.
    validate_portal_target(&state.pool, ticket_id, requester.user_id).await?;
    let _permit =
        acquire_upload_permit(&state, requester.tenant_id, requester.user_id, None).await?;
    let single_upload_max_bytes = state
        .config
        .attachment_max_bytes
        .min(state.config.attachment_part_bytes);
    let mut form = read_upload_form(
        multipart,
        single_upload_max_bytes,
        state.config.attachment_upload_idle_timeout,
        state.config.attachment_upload_total_timeout,
    )
    .await?;
    // Requesters can only attach public, ticket-level files.
    form.comment_id = None;

    let record = store_attachment(
        &state.pool,
        store,
        requester.tenant_id,
        state.config.tenant_max_attachment_bytes,
        ticket_id,
        requester.user_id,
        CommentVisibility::Public,
        form,
        &ctx.request_id,
    )
    .await?;
    Ok((StatusCode::CREATED, ApiOk(record)))
}

/// Download any attachment (active or archived) as an operator.
#[utoipa::path(
    get,
    path = "/api/v1/attachments/{id}/download",
    operation_id = "attachments_download",
    tag = "attachments",
    security(("bearer_auth" = [])),
    params(("id" = Uuid, Path, description = "Attachment UUID")),
    responses(
        (status = 200, description = "File bytes", content_type = "application/octet-stream", body = String),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
        (status = 403, description = "Operator role required", body = ErrorResponse),
        (status = 404, description = "Attachment not found", body = ErrorResponse),
        (status = 503, description = "Attachment storage is not configured", body = ErrorResponse),
    )
)]
pub async fn download_attachment(
    State(state): State<AppState>,
    OperatorUser(operator): OperatorUser,
    Path(attachment_id): Path<Uuid>,
) -> Result<Response, ApiError> {
    let store = storage(&state)?;
    let stored = find_attachment(&state.pool, operator.tenant_id, attachment_id).await?;
    file_response(store, stored, false).await
}

/// Issue a short-lived link so the browser can stream an attachment straight to disk as an operator.
#[utoipa::path(
    post,
    path = "/api/v1/attachments/{id}/download-link",
    operation_id = "attachments_download_link",
    tag = "attachments",
    security(("bearer_auth" = [])),
    params(("id" = Uuid, Path, description = "Attachment UUID")),
    responses(
        (status = 200, description = "Download link", body = ApiResponse<AttachmentDownloadLink>),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
        (status = 403, description = "Operator role required", body = ErrorResponse),
        (status = 404, description = "Attachment not found", body = ErrorResponse),
        (status = 503, description = "Attachment storage is not configured", body = ErrorResponse),
    )
)]
pub async fn attachment_download_link(
    State(state): State<AppState>,
    OperatorReader(operator): OperatorReader,
    Path(attachment_id): Path<Uuid>,
) -> Result<ApiOk<AttachmentDownloadLink>, ApiError> {
    let store = storage(&state)?;
    let stored = find_attachment(&state.pool, operator.tenant_id, attachment_id).await?;
    download_link(&state, store, stored).await
}

/// Download an attachment authorized by a `download-link` token instead of a bearer token.
///
/// Always served as `attachment` so the browser's download manager streams it to disk.
#[utoipa::path(
    get,
    path = "/api/v1/attachments/download",
    operation_id = "attachments_download_with_token",
    tag = "attachments",
    params(DownloadTokenQuery),
    responses(
        (status = 200, description = "File bytes", content_type = "application/octet-stream", body = String),
        (status = 401, description = "Missing, invalid, or expired token", body = ErrorResponse),
        (status = 404, description = "Attachment not found", body = ErrorResponse),
        (status = 503, description = "Attachment storage is not configured", body = ErrorResponse),
    )
)]
pub async fn download_attachment_with_token(
    State(state): State<AppState>,
    Query(query): Query<DownloadTokenQuery>,
) -> Result<Response, ApiError> {
    let attachment_id = state.jwt.verify_download_token(&query.token)?;
    let store = storage(&state)?;
    // ponytail: authorization happens when the link is issued; a visibility change inside
    // the token lifetime is not re-checked here.
    let stored = find_authorized_attachment(&state.pool, attachment_id).await?;
    file_response(store, stored, true).await
}

/// Download a `public` attachment of the authenticated requester's own ticket.
#[utoipa::path(
    get,
    path = "/api/v1/portal/tickets/{id}/attachments/{attachment_id}/download",
    operation_id = "portal_download_attachment",
    tag = "portal",
    security(("bearer_auth" = [])),
    params(
        ("id" = Uuid, Path, description = "Ticket UUID"),
        ("attachment_id" = Uuid, Path, description = "Attachment UUID"),
    ),
    responses(
        (status = 200, description = "File bytes", content_type = "application/octet-stream", body = String),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
        (status = 403, description = "Requester role required", body = ErrorResponse),
        (status = 404, description = "Attachment not found, internal, or not owned by requester", body = ErrorResponse),
        (status = 503, description = "Attachment storage is not configured", body = ErrorResponse),
    )
)]
pub async fn portal_download_attachment(
    State(state): State<AppState>,
    RequesterUser(requester): RequesterUser,
    Path((ticket_id, attachment_id)): Path<(Uuid, Uuid)>,
) -> Result<Response, ApiError> {
    let store = storage(&state)?;
    let stored =
        find_requester_attachment(&state.pool, requester.user_id, ticket_id, attachment_id).await?;
    file_response(store, stored, false).await
}

/// Issue a short-lived link so the browser can stream a requester-visible attachment to disk.
#[utoipa::path(
    post,
    path = "/api/v1/portal/tickets/{id}/attachments/{attachment_id}/download-link",
    operation_id = "portal_attachment_download_link",
    tag = "portal",
    security(("bearer_auth" = [])),
    params(
        ("id" = Uuid, Path, description = "Ticket UUID"),
        ("attachment_id" = Uuid, Path, description = "Attachment UUID"),
    ),
    responses(
        (status = 200, description = "Download link", body = ApiResponse<AttachmentDownloadLink>),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
        (status = 403, description = "Requester role required", body = ErrorResponse),
        (status = 404, description = "Attachment not found, internal, or not owned by requester", body = ErrorResponse),
        (status = 503, description = "Attachment storage is not configured", body = ErrorResponse),
    )
)]
pub async fn portal_attachment_download_link(
    State(state): State<AppState>,
    RequesterUser(requester): RequesterUser,
    Path((ticket_id, attachment_id)): Path<(Uuid, Uuid)>,
) -> Result<ApiOk<AttachmentDownloadLink>, ApiError> {
    let store = storage(&state)?;
    let stored =
        find_requester_attachment(&state.pool, requester.user_id, ticket_id, attachment_id).await?;
    download_link(&state, store, stored).await
}

/// Issue a link only once the object is known to exist: the browser's download manager, not
/// the app, sees errors from the link itself, so missing objects and storage outages must
/// surface here.
async fn download_link(
    state: &AppState,
    store: &Arc<dyn AttachmentStore>,
    stored: StoredAttachment,
) -> Result<ApiOk<AttachmentDownloadLink>, ApiError> {
    store
        .head(&StorePath::from(stored.storage_key.as_str()))
        .await
        .map_err(store_error)?;
    let token = state.jwt.issue_download_token(stored.record.id)?;
    Ok(ApiOk(AttachmentDownloadLink {
        url: format!("/api/v1/attachments/download?token={token}"),
    }))
}

/// Load an attachment of `tenant_id`.
async fn find_attachment(
    pool: &PgPool,
    tenant_id: Uuid,
    attachment_id: Uuid,
) -> Result<StoredAttachment, ApiError> {
    let sql = format!(
        "SELECT {ATTACHMENT_COLUMNS}, storage_key FROM ticket_attachments
         WHERE id = $1 AND tenant_id = $2"
    );
    sqlx::query_as(&sql)
        .bind(attachment_id)
        .bind(tenant_id)
        .fetch_optional(pool)
        .await?
        .ok_or(ApiError::NotFound)
}

/// Load an attachment of any tenant. Only for an ID taken from a verified download token,
/// which was issued after the access check.
async fn find_authorized_attachment(
    pool: &PgPool,
    attachment_id: Uuid,
) -> Result<StoredAttachment, ApiError> {
    let sql =
        format!("SELECT {ATTACHMENT_COLUMNS}, storage_key FROM ticket_attachments WHERE id = $1");
    sqlx::query_as(&sql)
        .bind(attachment_id)
        .fetch_optional(pool)
        .await?
        .ok_or(ApiError::NotFound)
}

/// A `public` attachment of one of the requester's own portal tickets.
async fn find_requester_attachment(
    pool: &PgPool,
    requester_id: Uuid,
    ticket_id: Uuid,
    attachment_id: Uuid,
) -> Result<StoredAttachment, ApiError> {
    let sql = format!(
        "SELECT {ATTACHMENT_COLUMNS}, storage_key
         FROM ticket_attachments
         WHERE id = $1
           AND ticket_id = $2
           AND {REQUESTER_VISIBLE_FILTER}
           AND ticket_id IN (
               SELECT id FROM tickets
               WHERE {}
           )",
        portal_access_predicate("tickets", 3)
    );
    sqlx::query_as(&sql)
        .bind(attachment_id)
        .bind(ticket_id)
        .bind(requester_id)
        .fetch_optional(pool)
        .await?
        .ok_or(ApiError::NotFound)
}

/// Remove an attachment as an operator, recording `attachment_removed` in the audit log.
#[utoipa::path(
    delete,
    path = "/api/v1/attachments/{id}",
    operation_id = "attachments_delete",
    tag = "attachments",
    security(("bearer_auth" = [])),
    params(("id" = Uuid, Path, description = "Attachment UUID")),
    responses(
        (status = 204, description = "Attachment removed"),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
        (status = 403, description = "Operator role required", body = ErrorResponse),
        (status = 404, description = "Attachment not found", body = ErrorResponse),
        (status = 503, description = "Attachment storage is not configured", body = ErrorResponse),
    )
)]
pub async fn delete_attachment(
    State(state): State<AppState>,
    OperatorUser(operator): OperatorUser,
    Path(attachment_id): Path<Uuid>,
    Extension(ctx): Extension<RequestContext>,
) -> Result<StatusCode, ApiError> {
    let store = storage(&state)?;

    let audit_id = Uuid::now_v7();
    let sql = format!(
        "WITH deleted AS (
             DELETE FROM ticket_attachments
             WHERE id = $1 AND tenant_id = $5
             RETURNING {ATTACHMENT_COLUMNS}, storage_key, tenant_id
         ),
         audit AS (
             INSERT INTO ticket_audit_logs (id, ticket_id, actor_id, action, diffs, request_id, tenant_id)
             SELECT
                 $2,
                 d.ticket_id,
                 $3,
                 'attachment_removed',
                 jsonb_build_object(
                     'attachment_id', jsonb_build_object('before', to_jsonb(d.id), 'after', 'null'::jsonb),
                     'filename', jsonb_build_object('before', to_jsonb(d.filename), 'after', 'null'::jsonb),
                     'visibility', jsonb_build_object('before', to_jsonb(d.visibility), 'after', 'null'::jsonb),
                     'content_type', jsonb_build_object('before', to_jsonb(d.content_type), 'after', 'null'::jsonb),
                     'size_bytes', jsonb_build_object('before', to_jsonb(d.size_bytes), 'after', 'null'::jsonb),
                     'sha256', jsonb_build_object('before', to_jsonb(d.sha256), 'after', 'null'::jsonb)
                 ) || CASE
                     WHEN d.comment_id IS NOT NULL THEN
                         jsonb_build_object(
                             'comment_id',
                             jsonb_build_object('before', to_jsonb(d.comment_id), 'after', 'null'::jsonb)
                         )
                     ELSE '{{}}'::jsonb
                 END,
                 $4,
                 d.tenant_id
             FROM deleted d
         )
         SELECT {ATTACHMENT_COLUMNS}, storage_key FROM deleted"
    );
    let stored: StoredAttachment = sqlx::query_as(&sql)
        .bind(attachment_id)
        .bind(audit_id)
        .bind(operator.user_id)
        .bind(&ctx.request_id)
        .bind(operator.tenant_id)
        .fetch_optional(&state.pool)
        .await?
        .ok_or(ApiError::NotFound)?;

    // ponytail: best-effort object delete; a failure leaves an orphan object (add a GC sweep if it matters).
    delete_object_best_effort(store, &stored.storage_key).await;
    Ok(StatusCode::NO_CONTENT)
}

/// Validate that the operator target ticket exists in `tenant_id` and that any already-synced comment belongs
/// to the ticket without exposing an attachment on an internal comment as `public`.
pub(super) async fn validate_operator_target(
    pool: &PgPool,
    tenant_id: Uuid,
    ticket_id: Uuid,
    comment_id: Option<Uuid>,
    visibility: CommentVisibility,
) -> Result<(), ApiError> {
    let ticket_comment: Option<(Option<Uuid>, Option<String>)> = sqlx::query_as(
        "SELECT c.ticket_id, c.visibility
         FROM tickets t
         LEFT JOIN ticket_comments c ON c.id = $2 AND c.tenant_id = t.tenant_id
         WHERE t.id = $1
           AND t.tenant_id = $3",
    )
    .bind(ticket_id)
    .bind(comment_id)
    .bind(tenant_id)
    .fetch_optional(pool)
    .await?;
    let (comment_owner, comment_visibility) = ticket_comment.ok_or(ApiError::NotFound)?;
    if let (Some(owner), Some(comment_visibility)) = (comment_owner, comment_visibility) {
        if owner != ticket_id {
            return Err(ApiError::Validation(
                "'comment_id' belongs to a different ticket".to_string(),
            ));
        }
        if comment_visibility == "internal" && visibility == CommentVisibility::Public {
            return Err(ApiError::Validation(
                "attachments on internal comments must be internal".to_string(),
            ));
        }
    }
    Ok(())
}

/// Validate that a requester owns the target portal ticket and that the ticket is still open.
pub(super) async fn validate_portal_target(
    pool: &PgPool,
    ticket_id: Uuid,
    requester_id: Uuid,
) -> Result<(), ApiError> {
    let sql = format!(
        "SELECT t.status, COALESCE(o.is_closed, FALSE)
         FROM tickets t
         LEFT JOIN ticket_field_definitions f
           ON f.tenant_id = t.tenant_id
          AND f.scope = t.ticket_type
          AND f.field_key = 'status'
          AND f.storage_kind = 'status'
         LEFT JOIN ticket_field_options o
           ON o.field_definition_id = f.id
          AND o.option_key = t.status
         WHERE t.id = $1
           AND {}",
        portal_access_predicate("t", 2)
    );
    let row: Option<(String, bool)> = sqlx::query_as(&sql)
        .bind(ticket_id)
        .bind(requester_id)
        .fetch_optional(pool)
        .await?;
    let (status, is_closed) = row.ok_or(ApiError::NotFound)?;
    if is_closed {
        return Err(ApiError::Validation(format!(
            "cannot attach files to ticket in closed status '{status}'"
        )));
    }
    Ok(())
}

fn storage(state: &AppState) -> Result<&Arc<dyn AttachmentStore>, ApiError> {
    state.storage.as_ref().ok_or_else(|| {
        ApiError::ServiceUnavailable("attachment storage is not configured".to_string())
    })
}

/// Check the tenant quota, put the bytes into object storage, then under a per-tenant advisory
/// lock re-verify the quota, lock the ticket, insert metadata, and log the audit row atomically.
#[allow(clippy::too_many_arguments)]
async fn store_attachment(
    pool: &PgPool,
    store: &Arc<dyn AttachmentStore>,
    tenant_id: Uuid,
    max_tenant_bytes: u64,
    ticket_id: Uuid,
    actor_id: Uuid,
    visibility: CommentVisibility,
    form: UploadForm,
    request_id: &str,
) -> Result<TicketAttachmentRecord, ApiError> {
    let additional_bytes = u64::try_from(form.size_bytes)
        .map_err(|_| ApiError::Internal(anyhow::anyhow!("negative attachment size_bytes")))?;
    // Fast pre-check before touching object storage so clearly over-quota callers do not write objects.
    {
        let mut conn = pool.acquire().await?;
        check_attachment_quota(
            &mut conn,
            tenant_id,
            additional_bytes,
            max_tenant_bytes,
            None,
            false,
        )
        .await?;
    }

    let id = Uuid::now_v7();
    let audit_id = Uuid::now_v7();
    let storage_key = format!("tickets/{ticket_id}/{id}");
    let diffs = attachment_added_diffs(
        id,
        form.comment_id,
        &form.filename,
        visibility.as_str(),
        &form.content_type,
        form.size_bytes,
        &form.sha256,
    );

    // ponytail: file chunks buffered in memory (bounded by ATTACHMENT_MAX_BYTES); stream multipart parts if limits grow.
    store
        .put(&StorePath::from(storage_key.as_str()), form.payload)
        .await
        .map_err(|err| ApiError::Internal(anyhow::Error::new(err)))?;

    let mut tx = match pool.begin().await {
        Ok(tx) => tx,
        Err(err) => {
            delete_object_best_effort(store, &storage_key).await;
            return Err(err.into());
        }
    };

    if let Err(err) = check_attachment_quota(
        &mut tx,
        tenant_id,
        additional_bytes,
        max_tenant_bytes,
        None,
        true,
    )
    .await
    {
        let _ = tx.rollback().await;
        delete_object_best_effort(store, &storage_key).await;
        return Err(err);
    }

    // FOR SHARE serializes with the archive sweep so the new row inherits the final archive flag.
    let sql = format!(
        "WITH locked_ticket AS (
             SELECT is_archived, tenant_id FROM tickets WHERE id = $2 AND tenant_id = $14 FOR SHARE
         ),
         inserted AS (
             INSERT INTO ticket_attachments (
                 id, ticket_id, comment_id, uploaded_by, visibility, filename,
                 content_type, size_bytes, storage_key, sha256, is_archived, tenant_id
             )
             SELECT $1, $2, $3, $4, $5, $6, $7, $8, $9, $10,
                    locked_ticket.is_archived, locked_ticket.tenant_id
             FROM locked_ticket
             RETURNING {ATTACHMENT_COLUMNS}
         ),
         audit AS (
             INSERT INTO ticket_audit_logs (id, ticket_id, actor_id, action, diffs, request_id, tenant_id)
             SELECT $11, inserted.ticket_id, $4, 'attachment_added', $12, $13, locked_ticket.tenant_id
             FROM inserted, locked_ticket
         )
         SELECT {ATTACHMENT_COLUMNS} FROM inserted"
    );
    let inserted: Result<TicketAttachmentRecord, ApiError> = sqlx::query_as(&sql)
        .bind(id)
        .bind(ticket_id)
        .bind(form.comment_id)
        .bind(actor_id)
        .bind(visibility.as_str())
        .bind(&form.filename)
        .bind(&form.content_type)
        .bind(form.size_bytes)
        .bind(&storage_key)
        .bind(&form.sha256)
        .bind(audit_id)
        .bind(&diffs)
        .bind(request_id)
        .bind(tenant_id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(ApiError::from)
        .and_then(|row| row.ok_or(ApiError::NotFound));

    match inserted {
        Ok(record) => {
            if let Err(err) = tx.commit().await {
                delete_object_best_effort(store, &storage_key).await;
                return Err(err.into());
            }
            Ok(record)
        }
        Err(err) => {
            let _ = tx.rollback().await;
            delete_object_best_effort(store, &storage_key).await;
            Err(err)
        }
    }
}

async fn delete_object_best_effort(store: &Arc<dyn AttachmentStore>, storage_key: &str) {
    if let Err(err) = store.delete(&StorePath::from(storage_key)).await {
        tracing::warn!(error = ?err, storage_key, "failed to delete attachment object");
    }
}

fn attachment_added_diffs(
    attachment_id: Uuid,
    comment_id: Option<Uuid>,
    filename: &str,
    visibility: &str,
    content_type: &str,
    size_bytes: i64,
    sha256: &str,
) -> Value {
    let added = |value: Value| json!({ "before": null, "after": value });
    let mut diffs = json!({
        "attachment_id": added(json!(attachment_id)),
        "filename": added(json!(filename)),
        "visibility": added(json!(visibility)),
        "content_type": added(json!(content_type)),
        "size_bytes": added(json!(size_bytes)),
        "sha256": added(json!(sha256)),
    });
    if let Some(comment_id) = comment_id {
        diffs["comment_id"] = added(json!(comment_id));
    }
    diffs
}

async fn await_with_upload_timeouts<F, T>(
    future: F,
    deadline: tokio::time::Instant,
    idle_timeout: Duration,
) -> Result<T, ApiError>
where
    F: std::future::Future<Output = T>,
{
    let now = tokio::time::Instant::now();
    let Some(remaining) = deadline.checked_duration_since(now) else {
        return Err(ApiError::RequestTimeout(
            "attachment upload exceeded the total time limit".to_string(),
        ));
    };
    let step_timeout = remaining.min(idle_timeout);
    tokio::time::timeout(step_timeout, future)
        .await
        .map_err(|_| {
            if tokio::time::Instant::now() >= deadline {
                ApiError::RequestTimeout(
                    "attachment upload exceeded the total time limit".to_string(),
                )
            } else {
                ApiError::RequestTimeout("attachment upload timed out waiting for data".to_string())
            }
        })
}

async fn read_upload_form(
    mut multipart: Multipart,
    max_bytes: u64,
    idle_timeout: Duration,
    total_timeout: Duration,
) -> Result<UploadForm, ApiError> {
    let deadline = tokio::time::Instant::now() + total_timeout;
    let mut visibility = None;
    let mut comment_id = None;
    let mut file = None;

    while let Some(mut field) =
        await_with_upload_timeouts(multipart.next_field(), deadline, idle_timeout)
            .await?
            .map_err(multipart_error)?
    {
        match field.name() {
            Some("visibility") => {
                visibility = Some(
                    await_with_upload_timeouts(field.text(), deadline, idle_timeout)
                        .await?
                        .map_err(multipart_error)?,
                );
            }
            Some("comment_id") => {
                let raw = await_with_upload_timeouts(field.text(), deadline, idle_timeout)
                    .await?
                    .map_err(multipart_error)?;
                let raw = raw.trim();
                if !raw.is_empty() {
                    comment_id = Some(Uuid::parse_str(raw).map_err(|_| {
                        ApiError::Validation("'comment_id' must be a UUID".to_string())
                    })?);
                }
            }
            Some("file") => {
                let filename = sanitize_filename(field.file_name().unwrap_or_default());
                let content_type = normalize_content_type(field.content_type());
                validate_file_type(&filename, &content_type)?;

                let mut hasher = Sha256::new();
                let mut chunks: Vec<Bytes> = Vec::new();
                let mut size_bytes: u64 = 0;
                while let Some(chunk) =
                    await_with_upload_timeouts(field.chunk(), deadline, idle_timeout)
                        .await?
                        .map_err(multipart_error)?
                {
                    size_bytes = size_bytes.saturating_add(chunk.len() as u64);
                    if size_bytes > max_bytes {
                        return Err(ApiError::PayloadTooLarge(format!(
                            "file exceeds the {max_bytes}-byte limit"
                        )));
                    }
                    if !chunk.is_empty() {
                        hasher.update(&chunk);
                        chunks.push(chunk);
                    }
                }
                if size_bytes == 0 {
                    return Err(ApiError::Validation("'file' must not be empty".to_string()));
                }
                let size_bytes = i64::try_from(size_bytes).map_err(|_| {
                    ApiError::PayloadTooLarge(format!("file exceeds the {max_bytes}-byte limit"))
                })?;
                let sha256 = hex::encode(hasher.finalize());
                file = Some((
                    filename,
                    content_type,
                    PutPayload::from_iter(chunks),
                    size_bytes,
                    sha256,
                ));
            }
            _ => {
                while await_with_upload_timeouts(field.chunk(), deadline, idle_timeout)
                    .await?
                    .map_err(multipart_error)?
                    .is_some()
                {}
            }
        }
    }

    let (filename, content_type, payload, size_bytes, sha256) =
        file.ok_or_else(|| ApiError::Validation("'file' is required".to_string()))?;

    Ok(UploadForm {
        visibility,
        comment_id,
        filename,
        content_type,
        payload,
        size_bytes,
        sha256,
    })
}

fn multipart_error(err: axum::extract::multipart::MultipartError) -> ApiError {
    if err.status() == StatusCode::PAYLOAD_TOO_LARGE {
        ApiError::PayloadTooLarge("file exceeds the size limit".to_string())
    } else {
        ApiError::Validation(err.body_text())
    }
}

/// Return `true` for Unicode bidirectional control characters that can spoof displayed file extensions.
fn is_bidi_control(c: char) -> bool {
    matches!(
        c,
        '\u{061C}'
            | '\u{200E}'
            | '\u{200F}'
            | '\u{202A}'..='\u{202E}'
            | '\u{2066}'..='\u{2069}'
    )
}

fn validate_file_type(filename: &str, content_type: &str) -> Result<(), ApiError> {
    let normalized_name = filename.trim_end_matches(|c: char| {
        c == '.' || c.is_whitespace() || c.is_control() || is_bidi_control(c)
    });
    let extension = normalized_name
        .rsplit_once('.')
        .map(|(_, ext)| ext.to_ascii_lowercase())
        .unwrap_or_default();
    if BLOCKED_CONTENT_TYPES.contains(&content_type)
        || BLOCKED_EXTENSIONS.contains(&extension.as_str())
    {
        return Err(ApiError::Validation(format!(
            "file type '{content_type}' ('{filename}') is not allowed"
        )));
    }
    Ok(())
}

/// Keep only the base name, drop control and Unicode bidi characters, strip trailing dots and
/// whitespace (preventing Windows extension stripping), and cap the length at 255 characters.
fn sanitize_filename(raw: &str) -> String {
    let base = raw.rsplit(['/', '\\']).next().unwrap_or_default();
    let cleaned: String = base
        .chars()
        .filter(|&c| !c.is_control() && !is_bidi_control(c))
        .take(255)
        .collect();
    let trimmed = cleaned
        .trim()
        .trim_end_matches(|c: char| c == '.' || c.is_whitespace());
    if trimmed.is_empty() || trimmed == "." || trimmed == ".." {
        "attachment".to_string()
    } else {
        trimmed.to_string()
    }
}

/// Lowercase `type/subtype` without parameters, or `application/octet-stream` when malformed.
fn normalize_content_type(raw: Option<&str>) -> String {
    let essence = raw
        .unwrap_or_default()
        .split(';')
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    let is_token = |s: &str| {
        !s.is_empty()
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"!#$&-^_.+".contains(&b))
    };
    match essence.split_once('/') {
        Some((kind, sub)) if is_token(kind) && is_token(sub) => essence,
        _ => "application/octet-stream".to_string(),
    }
}

/// `Content-Disposition` value with an ASCII fallback and an RFC 5987 UTF-8 `filename*`.
fn content_disposition(disposition: &str, filename: &str) -> String {
    let ascii: String = filename
        .chars()
        .map(|c| {
            if c.is_ascii_graphic() && c != '"' && c != '\\' || c == ' ' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let mut encoded = String::new();
    for byte in filename.bytes() {
        if byte.is_ascii_alphanumeric() || b"!#$&+-.^_`|~".contains(&byte) {
            encoded.push(byte as char);
        } else {
            encoded.push_str(&format!("%{byte:02X}"));
        }
    }
    format!("{disposition}; filename=\"{ascii}\"; filename*=UTF-8''{encoded}")
}

fn store_error(err: object_store::Error) -> ApiError {
    match err {
        object_store::Error::NotFound { .. } => ApiError::NotFound,
        other => ApiError::Internal(anyhow::Error::new(other)),
    }
}

async fn file_response(
    store: &Arc<dyn AttachmentStore>,
    stored: StoredAttachment,
    force_attachment: bool,
) -> Result<Response, ApiError> {
    let result = store
        .get(&StorePath::from(stored.storage_key.as_str()))
        .await
        .map_err(store_error)?;
    let content_length = HeaderValue::from(result.meta.size);

    let record = stored.record;
    let inline = !force_attachment && INLINE_IMAGE_TYPES.contains(&record.content_type.as_str());
    // `normalize_content_type` only stores header-safe `type/subtype` tokens.
    let content_type = HeaderValue::from_str(&record.content_type)
        .map_err(|err| ApiError::Internal(anyhow::Error::new(err)))?;
    let disposition = HeaderValue::from_str(&content_disposition(
        if inline { "inline" } else { "attachment" },
        &record.filename,
    ))
    .map_err(|err| ApiError::Internal(anyhow::Error::new(err)))?;

    Ok((
        [
            (header::CONTENT_TYPE, content_type),
            (header::CONTENT_LENGTH, content_length),
            (header::CONTENT_DISPOSITION, disposition),
            (
                header::X_CONTENT_TYPE_OPTIONS,
                HeaderValue::from_static("nosniff"),
            ),
            (
                header::CONTENT_SECURITY_POLICY,
                HeaderValue::from_static("default-src 'none'; sandbox"),
            ),
            (
                header::CACHE_CONTROL,
                HeaderValue::from_static("private, no-store"),
            ),
            // Tell nginx to relay the stream instead of spooling large files to its temp dir.
            (
                header::HeaderName::from_static("x-accel-buffering"),
                HeaderValue::from_static("no"),
            ),
        ],
        // Stream from object storage instead of buffering whole files per download.
        Body::from_stream(result.into_stream()),
    )
        .into_response())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitizes_filenames_and_content_types() {
        assert_eq!(sanitize_filename("C:\\Users\\me\\log.txt"), "log.txt");
        assert_eq!(sanitize_filename("../../etc/passwd"), "passwd");
        assert_eq!(sanitize_filename("a\u{0}b\r\n.png"), "ab.png");
        assert_eq!(sanitize_filename(".."), "attachment");
        assert_eq!(sanitize_filename(""), "attachment");
        assert_eq!(sanitize_filename("..."), "attachment");
        assert_eq!(sanitize_filename("report.pdf."), "report.pdf");
        assert_eq!(sanitize_filename("tool.exe. . "), "tool.exe");
        assert_eq!(sanitize_filename(".gitignore"), ".gitignore");

        // Strips all Unicode bidirectional control characters (CWE-451 / F46).
        assert_eq!(
            sanitize_filename("invoice\u{202E}fdp.docm"),
            "invoicefdp.docm"
        );
        assert_eq!(
            sanitize_filename(
                "a\u{061C}\u{200E}\u{200F}\u{202A}\u{202B}\u{202C}\u{202D}\u{202E}\u{2066}\u{2067}\u{2068}\u{2069}b.txt"
            ),
            "ab.txt"
        );

        assert_eq!(
            normalize_content_type(Some("Image/PNG; charset=binary")),
            "image/png"
        );
        assert_eq!(
            normalize_content_type(Some("text/html\r\nX-Evil: 1")),
            "application/octet-stream"
        );
        assert_eq!(normalize_content_type(None), "application/octet-stream");
    }

    #[test]
    fn blocks_active_content() {
        assert!(validate_file_type("report.pdf", "application/pdf").is_ok());
        assert!(validate_file_type("x.png", "image/svg+xml").is_err());
        assert!(validate_file_type("page.HTML", "text/plain").is_err());
        assert!(validate_file_type("run.exe", "application/octet-stream").is_err());

        // Trailing dot and whitespace bypasses must be rejected (F48).
        for bypass in [
            "tool.exe.",
            "tool.exe..",
            "tool.exe. . ",
            "script.wsf. ",
            "macro.PS1...",
            "payload.exe\u{202E}",
        ] {
            assert!(
                validate_file_type(bypass, "application/octet-stream").is_err(),
                "expected '{bypass}' to be rejected"
            );
        }

        // Expanded executable/script/container denylist (F48).
        for ext in [
            "wsf",
            "jse",
            "vbe",
            "lnk",
            "pif",
            "cpl",
            "msp",
            "mst",
            "hta",
            "scr",
            "reg",
            "inf",
            "url",
            "appref-ms",
            "chm",
            "ps1",
            "psm1",
            "psd1",
            "ps1xml",
            "sh",
            "bash",
            "zsh",
            "csh",
            "ksh",
            "command",
            "action",
            "workflow",
            "jar",
            "jnlp",
            "iso",
            "img",
            "vhd",
            "vhdx",
            "scf",
            "gadget",
            "wsh",
            "vb",
            "vba",
        ] {
            let name = format!("file.{ext}");
            assert!(
                validate_file_type(&name, "application/octet-stream").is_err(),
                "expected '{name}' to be rejected"
            );
        }
    }

    #[test]
    fn encodes_content_disposition() {
        assert_eq!(
            content_disposition("attachment", "évidence \"1\".txt"),
            "attachment; filename=\"_vidence _1_.txt\"; filename*=UTF-8''%C3%A9vidence%20%221%22.txt"
        );
    }
}
