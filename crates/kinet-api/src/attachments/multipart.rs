//! Chunked multipart attachment upload endpoints for both operators and requesters.
//!
//! Upload sessions are persisted in `attachment_upload_sessions` so each fixed-size part can be
//! forwarded to object storage, verified, and retried idempotently without holding PostgreSQL
//! transactions or locks across object-storage network I/O.

use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use axum::body::{Body, HttpBody};
use axum::extract::{FromRequestParts, Path, Query, Request, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::IntoResponse;
use axum::{Extension, Json};
use bytes::{Bytes, BytesMut};
use chrono::{DateTime, Utc};
use object_store::multipart::PartId;
use object_store::path::Path as StorePath;
use object_store::PutPayload;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use sqlx::PgPool;
use utoipa::ToSchema;
use uuid::Uuid;

use super::gc::is_missing_upload_error;
use super::hash::ResumableSha256;
use super::{
    acquire_upload_permit, attachment_added_diffs, check_attachment_quota,
    delete_object_best_effort, normalize_content_type, sanitize_filename, storage,
    validate_file_type, validate_operator_target, validate_portal_target, AttachmentStore,
    TicketAttachmentRecord, UploadPermit, UploadTokenQuery, ATTACHMENT_COLUMNS,
    UPLOAD_PERMIT_TIMEOUT,
};
use crate::auth::jwt::UPLOAD_TOKEN_TTL_SECS;
use crate::auth::{AuthUser, OperatorUser, RequesterUser, Role};
use crate::config::ATTACHMENT_MAX_PARTS;
use crate::domain::comment::CommentVisibility;
use crate::error::{ApiError, ErrorResponse};
use crate::portal::routes::portal_access_predicate;
use crate::response::{ApiOk, ApiResponse, RequestContext};
use crate::AppState;

const WORKSPACE_OPS: &str = "ops";
const WORKSPACE_PORTAL: &str = "portal";

/// Extra headroom above `attachment_part_bytes` drained on early error responses (matches Nginx's
/// `6m` part body ceiling so `401`/`404`/`409`/`413` responses are never replaced by `502`).
const EARLY_REJECT_DRAIN_OVERHEAD_BYTES: u64 = 1024 * 1024;
/// Per-frame idle timeout when draining an unread request body before returning an early error.
const EARLY_REJECT_DRAIN_IDLE_TIMEOUT: Duration = Duration::from_secs(2);
/// Maximum total time spent draining an unread request body before returning an early error.
const EARLY_REJECT_DRAIN_TOTAL_TIMEOUT: Duration = Duration::from_secs(10);
/// How long a partly received file waits for its next global upload slot. Longer than for a new
/// upload, as giving up loses the file, but within Nginx's `proxy_send_timeout` of 120 seconds.
const NEXT_PART_PERMIT_TIMEOUT: Duration = Duration::from_secs(90);
/// How long an upload session stays open after its creation or its last accepted part.
const SESSION_LIFETIME: Duration = Duration::from_secs(60 * 60);

const SESSION_RESPONSE_COLUMNS: &str = "id AS upload_id, ticket_id, filename, content_type, \
     expected_size_bytes AS size_bytes, part_size_bytes, total_parts, \
     next_part_number, uploaded_bytes, expires_at";

const SESSION_FULL_COLUMNS: &str = "id, ticket_id, comment_id, uploaded_by, workspace, \
     visibility, filename, content_type, expected_size_bytes, part_size_bytes, total_parts, \
     storage_key, multipart_upload_id, next_part_number, uploaded_bytes, part_etags, \
     sha256_state, final_sha256, last_part_sha256, expires_at";

/// Request payload to initiate an operator multipart attachment upload session.
#[derive(Debug, Clone, Deserialize, ToSchema)]
pub struct CreateUploadRequest {
    /// Original filename supplied by the client (sanitized server-side).
    pub filename: String,
    /// Optional declared MIME type (normalized server-side).
    pub content_type: Option<String>,
    /// Total file size in bytes (`1..=attachment_max_bytes`).
    pub size_bytes: u64,
    /// Attachment visibility (`public` or `internal`).
    pub visibility: String,
    /// Optional comment UUID this attachment belongs to.
    pub comment_id: Option<Uuid>,
}

/// Request payload to initiate a requester portal multipart attachment upload session.
#[derive(Debug, Clone, Deserialize, ToSchema)]
pub struct PortalCreateUploadRequest {
    /// Original filename supplied by the client (sanitized server-side).
    pub filename: String,
    /// Optional declared MIME type (normalized server-side).
    pub content_type: Option<String>,
    /// Total file size in bytes (`1..=attachment_max_bytes`).
    pub size_bytes: u64,
}

/// Raw binary payload schema for multipart part uploads (OpenAPI only).
#[derive(Debug, ToSchema)]
#[schema(value_type = String, format = Binary)]
#[allow(dead_code)]
struct BinaryPartPayload(String);

/// Progress snapshot of an active multipart attachment upload session.
#[derive(Debug, Clone, Serialize, sqlx::FromRow, ToSchema)]
pub struct UploadSessionResponse {
    /// Upload session UUID (reused as the final attachment ID on completion).
    pub upload_id: Uuid,
    /// Target ticket UUID.
    pub ticket_id: Uuid,
    /// Sanitized filename.
    pub filename: String,
    /// Normalized MIME content type.
    pub content_type: String,
    /// Total expected file size in bytes.
    pub size_bytes: i64,
    /// Fixed byte size required for every non-final part.
    pub part_size_bytes: i32,
    /// Total number of parts required to complete the upload.
    pub total_parts: i32,
    /// Next 1-based part number expected by the server.
    pub next_part_number: i32,
    /// Total bytes accepted across parts `1..next_part_number`.
    pub uploaded_bytes: i64,
    /// Session idle expiration timestamp (extended on every accepted part).
    pub expires_at: DateTime<Utc>,
}

#[derive(Debug, Clone, sqlx::FromRow)]
struct UploadSessionRow {
    id: Uuid,
    ticket_id: Uuid,
    comment_id: Option<Uuid>,
    uploaded_by: Uuid,
    workspace: String,
    visibility: String,
    filename: String,
    content_type: String,
    expected_size_bytes: i64,
    part_size_bytes: i32,
    total_parts: i32,
    storage_key: String,
    multipart_upload_id: String,
    next_part_number: i32,
    uploaded_bytes: i64,
    part_etags: Value,
    sha256_state: Vec<u8>,
    final_sha256: Option<String>,
    last_part_sha256: Option<String>,
    expires_at: DateTime<Utc>,
}

impl UploadSessionRow {
    fn into_response(self) -> UploadSessionResponse {
        UploadSessionResponse {
            upload_id: self.id,
            ticket_id: self.ticket_id,
            filename: self.filename,
            content_type: self.content_type,
            size_bytes: self.expected_size_bytes,
            part_size_bytes: self.part_size_bytes,
            total_parts: self.total_parts,
            next_part_number: self.next_part_number,
            uploaded_bytes: self.uploaded_bytes,
            expires_at: self.expires_at,
        }
    }
}

/// Start a chunked multipart attachment upload session for a ticket (or comment) as an operator.
#[utoipa::path(
    post,
    path = "/api/v1/tickets/{id}/attachments/uploads",
    operation_id = "attachments_create_upload",
    tag = "attachments",
    security(("bearer_auth" = [])),
    params(("id" = Uuid, Path, description = "Ticket UUID")),
    request_body = CreateUploadRequest,
    responses(
        (status = 201, description = "Created multipart upload session", body = ApiResponse<UploadSessionResponse>),
        (status = 400, description = "Validation error or blocked file type", body = ErrorResponse),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
        (status = 403, description = "Operator role required", body = ErrorResponse),
        (status = 404, description = "Ticket not found", body = ErrorResponse),
        (status = 413, description = "File exceeds the size or part-count limit", body = ErrorResponse),
        (status = 503, description = "Attachment storage is not configured", body = ErrorResponse),
    )
)]
pub async fn create_upload_session(
    State(state): State<AppState>,
    OperatorUser(operator): OperatorUser,
    Path(ticket_id): Path<Uuid>,
    Json(req): Json<CreateUploadRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let store = storage(&state)?;
    let visibility = CommentVisibility::parse(req.visibility.trim())?;
    validate_operator_target(
        &state.pool,
        operator.tenant_id,
        ticket_id,
        req.comment_id,
        visibility,
    )
    .await?;
    let session = init_upload_session(
        &state,
        store,
        operator.tenant_id,
        ticket_id,
        req.comment_id,
        operator.user_id,
        WORKSPACE_OPS,
        visibility,
        &req.filename,
        req.content_type.as_deref(),
        req.size_bytes,
    )
    .await?;
    Ok((StatusCode::CREATED, ApiOk(session)))
}

/// Retrieve progress for an active operator multipart attachment upload session.
#[utoipa::path(
    get,
    path = "/api/v1/attachments/uploads/{upload_id}",
    operation_id = "attachments_get_upload",
    tag = "attachments",
    security(("bearer_auth" = [])),
    params(("upload_id" = Uuid, Path, description = "Upload session UUID")),
    responses(
        (status = 200, description = "Active upload session progress", body = ApiResponse<UploadSessionResponse>),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
        (status = 403, description = "Operator role required", body = ErrorResponse),
        (status = 404, description = "Upload session not found or expired", body = ErrorResponse),
        (status = 503, description = "Attachment storage is not configured", body = ErrorResponse),
    )
)]
pub async fn get_upload_session(
    State(state): State<AppState>,
    OperatorUser(operator): OperatorUser,
    Path(upload_id): Path<Uuid>,
) -> Result<impl IntoResponse, ApiError> {
    storage(&state)?;
    let session = load_active_session(&state.pool, upload_id, operator.user_id, WORKSPACE_OPS)
        .await?
        .ok_or(ApiError::NotFound)?;
    Ok(ApiOk(session.into_response()))
}

/// Upload the next sequential raw binary part of an operator multipart upload session.
#[utoipa::path(
    put,
    path = "/api/v1/attachments/uploads/{upload_id}/parts/{part_number}",
    operation_id = "attachments_upload_part",
    tag = "attachments",
    security(("bearer_auth" = [])),
    params(
        ("upload_id" = Uuid, Path, description = "Upload session UUID"),
        ("part_number" = i32, Path, description = "1-based sequential part number"),
    ),
    request_body(
        content = inline(BinaryPartPayload),
        content_type = "application/octet-stream",
        description = "Raw binary bytes for this part"
    ),
    responses(
        (status = 200, description = "Updated upload session progress", body = ApiResponse<UploadSessionResponse>),
        (status = 400, description = "Invalid part number or unexpected part length", body = ErrorResponse),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
        (status = 403, description = "Operator role required", body = ErrorResponse),
        (status = 404, description = "Upload session not found or expired", body = ErrorResponse),
        (status = 409, description = "Out-of-order part or conflicting retry payload", body = ErrorResponse),
        (status = 413, description = "Part exceeds the configured part size limit", body = ErrorResponse),
        (status = 429, description = "Another part of this session is still being received, or too many concurrent uploads; retry later", body = ErrorResponse),
        (status = 503, description = "Attachment storage is not configured or upload capacity is temporarily exhausted", body = ErrorResponse),
    )
)]
pub async fn upload_part(
    State(state): State<AppState>,
    req: Request,
) -> Result<impl IntoResponse, ApiError> {
    handle_part_upload_request(&state, WORKSPACE_OPS, req).await
}

/// Finalize an operator multipart upload session into a stored ticket attachment.
#[utoipa::path(
    post,
    path = "/api/v1/attachments/uploads/{upload_id}/complete",
    operation_id = "attachments_complete_upload",
    tag = "attachments",
    security(("bearer_auth" = [])),
    params(("upload_id" = Uuid, Path, description = "Upload session UUID")),
    responses(
        (status = 201, description = "Stored attachment metadata", body = ApiResponse<TicketAttachmentRecord>),
        (status = 400, description = "Upload incomplete or target validation failed", body = ErrorResponse),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
        (status = 403, description = "Operator role required", body = ErrorResponse),
        (status = 404, description = "Upload session not found or expired", body = ErrorResponse),
        (status = 503, description = "Attachment storage is not configured", body = ErrorResponse),
    )
)]
pub async fn complete_upload_session(
    State(state): State<AppState>,
    OperatorUser(operator): OperatorUser,
    Path(upload_id): Path<Uuid>,
    Extension(ctx): Extension<RequestContext>,
) -> Result<impl IntoResponse, ApiError> {
    let record = complete_upload_inner(
        &state,
        upload_id,
        operator.tenant_id,
        operator.user_id,
        WORKSPACE_OPS,
        &ctx.request_id,
    )
    .await?;
    Ok((StatusCode::CREATED, ApiOk(record)))
}

/// Abort an operator multipart upload session and discard uploaded parts on a best-effort basis.
#[utoipa::path(
    delete,
    path = "/api/v1/attachments/uploads/{upload_id}",
    operation_id = "attachments_abort_upload",
    tag = "attachments",
    security(("bearer_auth" = [])),
    params(("upload_id" = Uuid, Path, description = "Upload session UUID")),
    responses(
        (status = 204, description = "Upload session aborted"),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
        (status = 403, description = "Operator role required", body = ErrorResponse),
        (status = 404, description = "Upload session not found", body = ErrorResponse),
        (status = 503, description = "Attachment storage is not configured", body = ErrorResponse),
    )
)]
pub async fn abort_upload_session(
    State(state): State<AppState>,
    OperatorUser(operator): OperatorUser,
    Path(upload_id): Path<Uuid>,
) -> Result<StatusCode, ApiError> {
    abort_upload_inner(&state, upload_id, operator.user_id, WORKSPACE_OPS).await
}

/// Start a chunked multipart `public` attachment upload session on the requester's open ticket.
#[utoipa::path(
    post,
    path = "/api/v1/portal/tickets/{id}/attachments/uploads",
    operation_id = "portal_create_attachment_upload",
    tag = "portal",
    security(("bearer_auth" = [])),
    params(("id" = Uuid, Path, description = "Ticket UUID")),
    request_body = PortalCreateUploadRequest,
    responses(
        (status = 201, description = "Created multipart upload session", body = ApiResponse<UploadSessionResponse>),
        (status = 400, description = "Validation error, blocked file type, or closed ticket", body = ErrorResponse),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
        (status = 403, description = "Requester role required", body = ErrorResponse),
        (status = 404, description = "Ticket not found or not owned by requester", body = ErrorResponse),
        (status = 413, description = "File exceeds the size or part-count limit", body = ErrorResponse),
        (status = 503, description = "Attachment storage is not configured", body = ErrorResponse),
    )
)]
pub async fn portal_create_upload_session(
    State(state): State<AppState>,
    RequesterUser(requester): RequesterUser,
    Path(ticket_id): Path<Uuid>,
    Json(req): Json<PortalCreateUploadRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let store = storage(&state)?;
    validate_portal_target(&state.pool, ticket_id, requester.user_id).await?;
    let session = init_upload_session(
        &state,
        store,
        requester.tenant_id,
        ticket_id,
        None,
        requester.user_id,
        WORKSPACE_PORTAL,
        CommentVisibility::Public,
        &req.filename,
        req.content_type.as_deref(),
        req.size_bytes,
    )
    .await?;
    Ok((StatusCode::CREATED, ApiOk(session)))
}

/// Retrieve progress for an active requester portal multipart attachment upload session.
#[utoipa::path(
    get,
    path = "/api/v1/portal/attachments/uploads/{upload_id}",
    operation_id = "portal_get_attachment_upload",
    tag = "portal",
    security(("bearer_auth" = [])),
    params(("upload_id" = Uuid, Path, description = "Upload session UUID")),
    responses(
        (status = 200, description = "Active upload session progress", body = ApiResponse<UploadSessionResponse>),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
        (status = 403, description = "Requester role required", body = ErrorResponse),
        (status = 404, description = "Upload session not found or expired", body = ErrorResponse),
        (status = 503, description = "Attachment storage is not configured", body = ErrorResponse),
    )
)]
pub async fn portal_get_upload_session(
    State(state): State<AppState>,
    RequesterUser(requester): RequesterUser,
    Path(upload_id): Path<Uuid>,
) -> Result<impl IntoResponse, ApiError> {
    storage(&state)?;
    let session = load_active_session(&state.pool, upload_id, requester.user_id, WORKSPACE_PORTAL)
        .await?
        .ok_or(ApiError::NotFound)?;
    Ok(ApiOk(session.into_response()))
}

/// Upload the next sequential raw binary part of a requester portal multipart upload session.
#[utoipa::path(
    put,
    path = "/api/v1/portal/attachments/uploads/{upload_id}/parts/{part_number}",
    operation_id = "portal_upload_attachment_part",
    tag = "portal",
    security(("bearer_auth" = [])),
    params(
        ("upload_id" = Uuid, Path, description = "Upload session UUID"),
        ("part_number" = i32, Path, description = "1-based sequential part number"),
    ),
    request_body(
        content = inline(BinaryPartPayload),
        content_type = "application/octet-stream",
        description = "Raw binary bytes for this part"
    ),
    responses(
        (status = 200, description = "Updated upload session progress", body = ApiResponse<UploadSessionResponse>),
        (status = 400, description = "Invalid part number or unexpected part length", body = ErrorResponse),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
        (status = 403, description = "Requester role required", body = ErrorResponse),
        (status = 404, description = "Upload session not found or expired", body = ErrorResponse),
        (status = 409, description = "Out-of-order part or conflicting retry payload", body = ErrorResponse),
        (status = 413, description = "Part exceeds the configured part size limit", body = ErrorResponse),
        (status = 429, description = "Another part of this session is still being received, or too many concurrent uploads; retry later", body = ErrorResponse),
        (status = 503, description = "Attachment storage is not configured or upload capacity is temporarily exhausted", body = ErrorResponse),
    )
)]
pub async fn portal_upload_part(
    State(state): State<AppState>,
    req: Request,
) -> Result<impl IntoResponse, ApiError> {
    handle_part_upload_request(&state, WORKSPACE_PORTAL, req).await
}

/// Finalize a requester portal multipart upload session into a stored `public` attachment.
#[utoipa::path(
    post,
    path = "/api/v1/portal/attachments/uploads/{upload_id}/complete",
    operation_id = "portal_complete_attachment_upload",
    tag = "portal",
    security(("bearer_auth" = [])),
    params(("upload_id" = Uuid, Path, description = "Upload session UUID")),
    responses(
        (status = 201, description = "Stored public attachment metadata", body = ApiResponse<TicketAttachmentRecord>),
        (status = 400, description = "Upload incomplete or ticket closed before completion", body = ErrorResponse),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
        (status = 403, description = "Requester role required", body = ErrorResponse),
        (status = 404, description = "Upload session not found or expired", body = ErrorResponse),
        (status = 503, description = "Attachment storage is not configured", body = ErrorResponse),
    )
)]
pub async fn portal_complete_upload_session(
    State(state): State<AppState>,
    RequesterUser(requester): RequesterUser,
    Path(upload_id): Path<Uuid>,
    Extension(ctx): Extension<RequestContext>,
) -> Result<impl IntoResponse, ApiError> {
    let record = complete_upload_inner(
        &state,
        upload_id,
        requester.tenant_id,
        requester.user_id,
        WORKSPACE_PORTAL,
        &ctx.request_id,
    )
    .await?;
    Ok((StatusCode::CREATED, ApiOk(record)))
}

/// Abort a requester portal multipart upload session and discard uploaded parts on a best-effort basis.
#[utoipa::path(
    delete,
    path = "/api/v1/portal/attachments/uploads/{upload_id}",
    operation_id = "portal_abort_attachment_upload",
    tag = "portal",
    security(("bearer_auth" = [])),
    params(("upload_id" = Uuid, Path, description = "Upload session UUID")),
    responses(
        (status = 204, description = "Upload session aborted"),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
        (status = 403, description = "Requester role required", body = ErrorResponse),
        (status = 404, description = "Upload session not found", body = ErrorResponse),
        (status = 503, description = "Attachment storage is not configured", body = ErrorResponse),
    )
)]
pub async fn portal_abort_upload_session(
    State(state): State<AppState>,
    RequesterUser(requester): RequesterUser,
    Path(upload_id): Path<Uuid>,
) -> Result<StatusCode, ApiError> {
    abort_upload_inner(&state, upload_id, requester.user_id, WORKSPACE_PORTAL).await
}

/// Receive a whole file for an upload session, authorized by a token instead of a bearer token.
///
/// Lets an AI agent send a file with one plain `curl -T`, however many parts it takes. If the
/// upload breaks off after the first part, the session ends and a new URL is needed. If only the
/// final step fails, sending the file again finishes the upload.
#[utoipa::path(
    put,
    path = "/api/v1/attachments/upload",
    operation_id = "attachments_upload_with_token",
    tag = "attachments",
    params(UploadTokenQuery),
    request_body(
        content = inline(BinaryPartPayload),
        content_type = "application/octet-stream",
        description = "Raw bytes of the file, exactly as many as announced"
    ),
    responses(
        (status = 200, description = "Stored attachment metadata", body = ApiResponse<TicketAttachmentRecord>),
        (status = 400, description = "Unexpected file length, or the ticket was closed", body = ErrorResponse),
        (status = 401, description = "Missing, invalid, or expired token", body = ErrorResponse),
        (status = 404, description = "Upload session not found or expired", body = ErrorResponse),
        (status = 408, description = "The file arrived too slowly", body = ErrorResponse),
        (status = 409, description = "An earlier upload with this URL broke off", body = ErrorResponse),
        (status = 429, description = "This URL is already receiving the file, or too many concurrent uploads; retry later", body = ErrorResponse),
        (status = 503, description = "Attachment storage is not configured or upload capacity is temporarily exhausted", body = ErrorResponse),
    )
)]
pub async fn upload_with_token(
    State(state): State<AppState>,
    Query(query): Query<UploadTokenQuery>,
    headers: HeaderMap,
    mut body: Body,
) -> Result<ApiOk<TicketAttachmentRecord>, ApiError> {
    let result = receive_whole_file(&state, &query.token, &headers, &mut body).await;
    // The client may still be sending, and the file may be large: read on while the response is
    // on its way, as closing the connection now could cost the client the response.
    tokio::spawn(drain_unread_body(body, u64::MAX));
    result.map(ApiOk)
}

/// How long the session of an [`upload_with_token`] URL stays open after its creation or its last
/// stored part: long enough to start just before the token expires and then to receive one part.
fn token_session_lifetime(state: &AppState) -> Duration {
    Duration::from_secs(UPLOAD_TOKEN_TTL_SECS)
        + UPLOAD_PERMIT_TIMEOUT
        + state.config.attachment_upload_total_timeout
}

/// Let a new upload session end soon after the token of its [`upload_with_token`] URL, so that
/// unused URLs do not count against the user's open sessions and the tenant's quota for longer.
pub(crate) async fn end_session_with_token(
    state: &AppState,
    upload_id: Uuid,
) -> Result<(), ApiError> {
    sqlx::query(
        "UPDATE attachment_upload_sessions
         SET expires_at = NOW() + make_interval(secs => $2)
         WHERE id = $1",
    )
    .bind(upload_id)
    .bind(token_session_lifetime(state).as_secs_f64())
    .execute(&state.pool)
    .await?;
    Ok(())
}

async fn receive_whole_file(
    state: &AppState,
    token: &str,
    headers: &HeaderMap,
    body: &mut Body,
) -> Result<TicketAttachmentRecord, ApiError> {
    let (user, upload_id, request_id) = AuthUser::from_upload_token(state, token).await?;
    let tenant_id = user.tenant_id.ok_or(ApiError::Unauthorized)?;
    let workspace = if user.role == Role::Requester {
        WORKSPACE_PORTAL
    } else {
        WORKSPACE_OPS
    };
    // Held for the whole file, except for the global slot: the file must not lose its turn to its
    // own tenant halfway, and nothing else may touch the session meanwhile.
    let mut permit = acquire_upload_permit(state, tenant_id, user.user_id, Some(upload_id)).await?;
    let complete = || {
        complete_upload_inner(
            state,
            upload_id,
            tenant_id,
            user.user_id,
            workspace,
            &request_id,
        )
    };
    let Some(mut session) =
        load_active_session(&state.pool, upload_id, user.user_id, workspace).await?
    else {
        // Answers a repeated upload with the file stored the first time.
        return complete().await;
    };
    let abort = || abort_upload_inner(state, upload_id, user.user_id, workspace);
    // Otherwise an earlier attempt stored the whole file, and only the last step is missing.
    if session.next_part_number <= session.total_parts {
        if session.next_part_number != 1 {
            return Err(ApiError::BusinessConflict(
                "an earlier upload with this URL broke off; request a new URL".to_string(),
            ));
        }
        if content_length(headers)
            .is_some_and(|length| length != session.expected_size_bytes as u64)
        {
            return Err(wrong_file_size(&session));
        }
        if let Err(err) = store_whole_file(state, &mut permit, &mut session, body).await {
            // Until part 1 is stored, the same URL still works.
            if session.next_part_number > 1 {
                abort().await.ok();
            }
            return Err(err);
        }
    }
    let result = complete().await;
    if result.as_ref().is_err_and(|err| !may_complete_later(err)) {
        abort().await.ok();
    }
    result
}

/// Whether completing an upload may work on another try after it failed with `err`.
fn may_complete_later(err: &ApiError) -> bool {
    match err {
        // An earlier try used up the stored parts and failed after that.
        ApiError::Internal(err) => !err
            .downcast_ref::<object_store::Error>()
            .is_some_and(is_missing_upload_error),
        ApiError::ServiceUnavailable(_) | ApiError::GatewayTimeout(_) => true,
        _ => false,
    }
}

fn wrong_file_size(session: &UploadSessionRow) -> ApiError {
    ApiError::Validation(format!(
        "the file must have exactly the announced {} bytes",
        session.expected_size_bytes
    ))
}

/// Store all parts of a new upload session from `body`, keeping `session` up to date.
///
/// The global slot of `permit` is passed on after every part, so that a large or slow file does not
/// keep other tenants waiting for longer than one part takes.
async fn store_whole_file(
    state: &AppState,
    permit: &mut UploadPermit,
    session: &mut UploadSessionRow,
    body: &mut Body,
) -> Result<(), ApiError> {
    let idle_timeout = state.config.attachment_upload_idle_timeout;
    // Received bytes that belong to the next part.
    let mut rest = Bytes::new();
    for part_number in 1..=session.total_parts {
        if part_number > 1 {
            let deadline = tokio::time::Instant::now() + NEXT_PART_PERMIT_TIMEOUT;
            state.upload_limiter.renew_global(permit, deadline).await?;
        }
        let part_len = expected_part_len(session, part_number)?;
        let mut part = BytesMut::with_capacity(part_len);
        let deadline = tokio::time::Instant::now() + state.config.attachment_upload_total_timeout;
        loop {
            part.extend_from_slice(&rest.split_to(rest.len().min(part_len - part.len())));
            if part.len() == part_len {
                break;
            }
            rest = next_chunk(body, deadline, idle_timeout)
                .await?
                .ok_or_else(|| wrong_file_size(session))?;
        }
        let lifetime = token_session_lifetime(state);
        *session = store_part(state, session, part_number, part.freeze(), lifetime).await?;
    }
    permit.release_global();

    let deadline = tokio::time::Instant::now() + idle_timeout;
    while rest.is_empty() {
        match next_chunk(body, deadline, idle_timeout).await? {
            Some(chunk) => rest = chunk,
            None => return Ok(()),
        }
    }
    Err(wrong_file_size(session))
}

#[allow(clippy::too_many_arguments)]
async fn init_upload_session(
    state: &AppState,
    store: &Arc<dyn AttachmentStore>,
    tenant_id: Uuid,
    ticket_id: Uuid,
    comment_id: Option<Uuid>,
    actor_id: Uuid,
    workspace: &str,
    visibility: CommentVisibility,
    raw_filename: &str,
    raw_content_type: Option<&str>,
    size_bytes: u64,
) -> Result<UploadSessionResponse, ApiError> {
    let filename = sanitize_filename(raw_filename);
    let content_type = normalize_content_type(raw_content_type);
    validate_file_type(&filename, &content_type)?;

    if size_bytes == 0 {
        return Err(ApiError::Validation(
            "'size_bytes' must be greater than 0".to_string(),
        ));
    }
    if size_bytes > state.config.attachment_max_bytes {
        return Err(ApiError::PayloadTooLarge(format!(
            "file exceeds the {}-byte limit",
            state.config.attachment_max_bytes
        )));
    }
    let expected_size_bytes = i64::try_from(size_bytes).map_err(|_| {
        ApiError::PayloadTooLarge(format!(
            "file exceeds the {}-byte limit",
            state.config.attachment_max_bytes
        ))
    })?;

    let part_size_u64 = state.config.attachment_part_bytes;
    let part_size_bytes = i32::try_from(part_size_u64).map_err(|_| {
        ApiError::Internal(anyhow::anyhow!(
            "configured attachment_part_bytes {part_size_u64} exceeds i32"
        ))
    })?;
    if part_size_bytes <= 0 {
        return Err(ApiError::Internal(anyhow::anyhow!(
            "configured attachment_part_bytes must be positive"
        )));
    }

    let total_parts_u64 = size_bytes.div_ceil(part_size_u64);
    if total_parts_u64 > ATTACHMENT_MAX_PARTS {
        return Err(ApiError::PayloadTooLarge(format!(
            "upload exceeds the {ATTACHMENT_MAX_PARTS}-part limit"
        )));
    }
    let total_parts = i32::try_from(total_parts_u64).map_err(|_| {
        ApiError::PayloadTooLarge(format!(
            "upload exceeds the {ATTACHMENT_MAX_PARTS}-part limit"
        ))
    })?;

    let open_session_limit = Some((actor_id, state.config.max_open_upload_sessions_per_user));
    // Fast pre-check before touching object storage so over-quota callers do not create orphan uploads.
    {
        let mut conn = state.pool.acquire().await?;
        check_attachment_quota(
            &mut conn,
            tenant_id,
            size_bytes,
            state.config.tenant_max_attachment_bytes,
            open_session_limit,
            false,
        )
        .await?;
    }

    let upload_id = Uuid::now_v7();
    let storage_key = format!("tickets/{ticket_id}/{upload_id}");
    let initial_sha256 = ResumableSha256::initial_state();

    // Create the multipart upload outside any database transaction.
    let multipart_upload_id = store
        .create_multipart(&StorePath::from(storage_key.as_str()))
        .await
        .map_err(|err| ApiError::Internal(anyhow::Error::new(err)))?;

    let mut tx = match state.pool.begin().await {
        Ok(tx) => tx,
        Err(err) => {
            abort_multipart_best_effort(store, &storage_key, &multipart_upload_id).await;
            return Err(err.into());
        }
    };

    if let Err(err) = check_attachment_quota(
        &mut tx,
        tenant_id,
        size_bytes,
        state.config.tenant_max_attachment_bytes,
        open_session_limit,
        true,
    )
    .await
    {
        let _ = tx.rollback().await;
        abort_multipart_best_effort(store, &storage_key, &multipart_upload_id).await;
        return Err(err);
    }

    let sql = format!(
        "INSERT INTO attachment_upload_sessions (
             id, ticket_id, comment_id, uploaded_by, workspace, visibility,
             filename, content_type, expected_size_bytes, part_size_bytes, total_parts,
             storage_key, multipart_upload_id, sha256_state, expires_at, tenant_id
         )
         VALUES (
             $1, $2, $3, $4, $5, $6,
             $7, $8, $9, $10, $11,
             $12, $13, $14, NOW() + make_interval(secs => $16), $15
         )
         RETURNING {SESSION_RESPONSE_COLUMNS}"
    );
    let inserted = sqlx::query_as::<_, UploadSessionResponse>(&sql)
        .bind(upload_id)
        .bind(ticket_id)
        .bind(comment_id)
        .bind(actor_id)
        .bind(workspace)
        .bind(visibility.as_str())
        .bind(&filename)
        .bind(&content_type)
        .bind(expected_size_bytes)
        .bind(part_size_bytes)
        .bind(total_parts)
        .bind(&storage_key)
        .bind(&multipart_upload_id)
        .bind(&initial_sha256[..])
        .bind(tenant_id)
        .bind(SESSION_LIFETIME.as_secs_f64())
        .fetch_one(&mut *tx)
        .await;

    match inserted {
        Ok(session) => {
            if let Err(err) = tx.commit().await {
                abort_multipart_best_effort(store, &storage_key, &multipart_upload_id).await;
                return Err(err.into());
            }
            Ok(session)
        }
        Err(err) => {
            let _ = tx.rollback().await;
            abort_multipart_best_effort(store, &storage_key, &multipart_upload_id).await;
            Err(err.into())
        }
    }
}

/// Extract auth/path parameters and run `upload_part_inner`, draining any unread part body before
/// returning early errors so reverse proxies with `proxy_request_buffering off` deliver the real
/// `401`/`403`/`404`/`409`/`413`/`429`/`503` JSON error instead of turning a TCP reset into `502`.
async fn handle_part_upload_request(
    state: &AppState,
    workspace: &str,
    req: Request,
) -> Result<ApiOk<UploadSessionResponse>, ApiError> {
    let (mut parts, mut body) = req.into_parts();
    let result: Result<UploadSessionResponse, ApiError> = async {
        let (tenant_id, actor_id) = if workspace == WORKSPACE_OPS {
            let user = OperatorUser::from_request_parts(&mut parts, state).await?.0;
            (user.tenant_id, user.user_id)
        } else {
            let user = RequesterUser::from_request_parts(&mut parts, state)
                .await?
                .0;
            (user.tenant_id, user.user_id)
        };
        let Path((upload_id, part_number)) =
            Path::<(Uuid, i32)>::from_request_parts(&mut parts, state)
                .await
                .map_err(|err| ApiError::Validation(err.body_text()))?;
        upload_part_inner(
            state,
            upload_id,
            part_number,
            tenant_id,
            actor_id,
            workspace,
            &mut body,
        )
        .await
    }
    .await;

    match result {
        Ok(session) => Ok(ApiOk(session)),
        Err(err) => {
            let max_drain_bytes = state
                .config
                .attachment_part_bytes
                .saturating_add(EARLY_REJECT_DRAIN_OVERHEAD_BYTES);
            let too_long = content_length(&parts.headers).is_some_and(|len| len > max_drain_bytes);
            // Do not spend extra time draining a slow client that already hit a read timeout.
            if !too_long && !matches!(err, ApiError::RequestTimeout(_)) {
                drain_unread_body(body, max_drain_bytes).await;
            }
            Err(err)
        }
    }
}

fn content_length(headers: &HeaderMap) -> Option<u64> {
    headers
        .get(header::CONTENT_LENGTH)?
        .to_str()
        .ok()?
        .parse()
        .ok()
}

/// Read and discard the rest of `body`, up to `max_drain_bytes` and for a short time only.
async fn drain_unread_body(body: Body, max_drain_bytes: u64) {
    if body.is_end_stream() {
        return;
    }

    let deadline = tokio::time::Instant::now() + EARLY_REJECT_DRAIN_TOTAL_TIMEOUT;
    let mut body = std::pin::pin!(body);
    let mut drained: u64 = 0;

    while drained <= max_drain_bytes {
        let now = tokio::time::Instant::now();
        let Some(remaining) = deadline.checked_duration_since(now) else {
            break;
        };
        let step_timeout = remaining.min(EARLY_REJECT_DRAIN_IDLE_TIMEOUT);
        let next_frame = tokio::time::timeout(
            step_timeout,
            std::future::poll_fn(|cx| body.as_mut().poll_frame(cx)),
        )
        .await;
        match next_frame {
            Ok(Some(Ok(frame))) => {
                if let Ok(chunk) = frame.into_data() {
                    drained = drained.saturating_add(chunk.len() as u64);
                }
            }
            Ok(None) | Ok(Some(Err(_))) | Err(_) => break,
        }
    }
}

async fn upload_part_inner(
    state: &AppState,
    upload_id: Uuid,
    part_number: i32,
    tenant_id: Uuid,
    actor_id: Uuid,
    workspace: &str,
    body: &mut Body,
) -> Result<UploadSessionResponse, ApiError> {
    let session = load_active_session(&state.pool, upload_id, actor_id, workspace)
        .await?
        .ok_or(ApiError::NotFound)?;

    if part_number < 1 || part_number > session.total_parts {
        return Err(ApiError::Validation(format!(
            "part_number must be between 1 and {}",
            session.total_parts
        )));
    }

    if part_number > session.next_part_number {
        return Err(ApiError::BusinessConflict(format!(
            "expected part {}, got {part_number}",
            session.next_part_number
        )));
    }
    if part_number < session.next_part_number - 1 {
        return Err(ApiError::BusinessConflict(format!(
            "part {part_number} is no longer the last uploaded part"
        )));
    }

    // Acquire scoped (per-session, per-user, per-tenant) and global permits before reading the body.
    let _permit = acquire_upload_permit(state, tenant_id, actor_id, Some(upload_id)).await?;

    let expected_len = expected_part_len(&session, part_number)?;
    let bytes = read_part_body(
        body,
        expected_len,
        state.config.attachment_part_bytes,
        state.config.attachment_upload_idle_timeout,
        state.config.attachment_upload_total_timeout,
    )
    .await?;
    if bytes.len() != expected_len {
        return Err(ApiError::Validation(format!(
            "part {part_number} must be exactly {expected_len} bytes, got {}",
            bytes.len()
        )));
    }
    let session = store_part(state, &session, part_number, bytes, SESSION_LIFETIME).await?;
    Ok(session.into_response())
}

/// Store the complete part `part_number` and return the session as it is afterwards, open for
/// another `lifetime`.
///
/// `session` must be in the state in which that part is the next or the last uploaded one, and the
/// caller must hold an upload permit.
async fn store_part(
    state: &AppState,
    session: &UploadSessionRow,
    part_number: i32,
    bytes: Bytes,
    lifetime: Duration,
) -> Result<UploadSessionRow, ApiError> {
    let store = storage(state)?;
    let part_len = bytes.len() as i64;
    let part_sha256 = hex::encode(Sha256::digest(&bytes));
    if part_number == session.next_part_number - 1 {
        if session.last_part_sha256.as_deref() == Some(part_sha256.as_str()) {
            return Ok(session.clone());
        }
        return Err(ApiError::BusinessConflict(format!(
            "part {part_number} was already uploaded with different data"
        )));
    }

    let (next_sha256_state, final_sha256) = if part_number < session.total_parts {
        let next_state = ResumableSha256::update_aligned(&session.sha256_state, &bytes)
            .map_err(ApiError::Internal)?;
        (next_state.to_vec(), None)
    } else {
        let total_bytes = u64::try_from(session.expected_size_bytes)
            .map_err(|_| ApiError::Internal(anyhow::anyhow!("negative expected_size_bytes")))?;
        let digest = ResumableSha256::finalize_chunk(&session.sha256_state, &bytes, total_bytes)
            .map_err(ApiError::Internal)?;
        (session.sha256_state.clone(), Some(digest))
    };

    // Upload the part outside any database transaction or row lock.
    let part_id = store
        .put_part(
            &StorePath::from(session.storage_key.as_str()),
            &session.multipart_upload_id,
            (part_number - 1) as usize,
            PutPayload::from(bytes),
        )
        .await
        .map_err(|err| ApiError::Internal(anyhow::Error::new(err)))?;

    let update_sql = format!(
        "UPDATE attachment_upload_sessions
         SET next_part_number = next_part_number + 1,
             uploaded_bytes = uploaded_bytes + $3,
             part_etags = part_etags || jsonb_build_array($4::text),
             sha256_state = $5,
             final_sha256 = $6,
             last_part_sha256 = $7,
             expires_at = NOW() + make_interval(secs => $10),
             updated_at = NOW()
         WHERE id = $1
           AND uploaded_by = $2
           AND workspace = $8
           AND next_part_number = $9
           AND expires_at > NOW()
         RETURNING {SESSION_FULL_COLUMNS}"
    );
    let updated: Option<UploadSessionRow> = sqlx::query_as(&update_sql)
        .bind(session.id)
        .bind(session.uploaded_by)
        .bind(part_len)
        .bind(&part_id.content_id)
        .bind(&next_sha256_state)
        .bind(final_sha256.as_deref())
        .bind(&part_sha256)
        .bind(&session.workspace)
        .bind(part_number)
        .bind(lifetime.as_secs_f64())
        .fetch_optional(&state.pool)
        .await?;

    if let Some(updated) = updated {
        return Ok(updated);
    }

    // Lost a concurrent CAS update: succeed idempotently only if the winner uploaded identical bytes.
    let current = load_active_session(
        &state.pool,
        session.id,
        session.uploaded_by,
        &session.workspace,
    )
    .await?
    .ok_or(ApiError::NotFound)?;
    if current.next_part_number == part_number + 1
        && current.last_part_sha256.as_deref() == Some(part_sha256.as_str())
    {
        Ok(current)
    } else {
        Err(ApiError::BusinessConflict(format!(
            "part {part_number} conflicts with current next_part_number {}",
            current.next_part_number
        )))
    }
}

async fn complete_upload_inner(
    state: &AppState,
    upload_id: Uuid,
    tenant_id: Uuid,
    actor_id: Uuid,
    workspace: &str,
    request_id: &str,
) -> Result<TicketAttachmentRecord, ApiError> {
    let store = storage(state)?;
    let Some(session) = load_active_session(&state.pool, upload_id, actor_id, workspace).await?
    else {
        if let Some(existing) =
            fetch_existing_attachment(&state.pool, upload_id, actor_id, workspace).await?
        {
            return Ok(existing);
        }
        return Err(ApiError::NotFound);
    };

    let final_sha256 = match session.final_sha256.as_deref() {
        Some(digest)
            if session.next_part_number == session.total_parts + 1
                && session.uploaded_bytes == session.expected_size_bytes =>
        {
            digest.to_string()
        }
        _ => {
            return Err(ApiError::Validation(
                "upload is incomplete; upload all parts before completing".to_string(),
            ));
        }
    };

    let part_ids = parse_part_ids(&session.part_etags, session.total_parts)?;

    if workspace == WORKSPACE_OPS {
        let visibility = CommentVisibility::parse(&session.visibility)?;
        validate_operator_target(
            &state.pool,
            tenant_id,
            session.ticket_id,
            session.comment_id,
            visibility,
        )
        .await?;
    } else if let Err(err) = validate_portal_target(&state.pool, session.ticket_id, actor_id).await
    {
        if matches!(err, ApiError::Validation(_)) {
            if let Some((storage_key, multipart_upload_id)) =
                delete_session_row(&state.pool, upload_id, actor_id, workspace).await?
            {
                abort_multipart_best_effort(store, &storage_key, &multipart_upload_id).await;
            }
        }
        return Err(err);
    }

    // Complete the multipart object outside any database transaction or row lock.
    if let Err(err) = store
        .complete_multipart(
            &StorePath::from(session.storage_key.as_str()),
            &session.multipart_upload_id,
            part_ids,
        )
        .await
    {
        if let Some(existing) =
            fetch_existing_attachment(&state.pool, upload_id, actor_id, workspace).await?
        {
            return Ok(existing);
        }
        return Err(ApiError::Internal(anyhow::Error::new(err)));
    }

    finalize_completed_attachment(
        &state.pool,
        store,
        &session,
        actor_id,
        workspace,
        &final_sha256,
        request_id,
    )
    .await
}

async fn finalize_completed_attachment(
    pool: &PgPool,
    store: &Arc<dyn AttachmentStore>,
    session: &UploadSessionRow,
    actor_id: Uuid,
    workspace: &str,
    final_sha256: &str,
    request_id: &str,
) -> Result<TicketAttachmentRecord, ApiError> {
    let mut tx = pool.begin().await?;
    let deleted: Option<Uuid> = match sqlx::query_scalar(
        "DELETE FROM attachment_upload_sessions
         WHERE id = $1 AND uploaded_by = $2 AND workspace = $3
         RETURNING id",
    )
    .bind(session.id)
    .bind(actor_id)
    .bind(workspace)
    .fetch_optional(&mut *tx)
    .await
    {
        Ok(row) => row,
        Err(err) => {
            let _ = tx.rollback().await;
            delete_object_best_effort(store, &session.storage_key).await;
            return Err(err.into());
        }
    };

    if deleted.is_none() {
        tx.commit().await?;
        if let Some(existing) =
            fetch_existing_attachment(pool, session.id, actor_id, workspace).await?
        {
            return Ok(existing);
        }
        let exists_any: bool =
            sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM ticket_attachments WHERE id = $1)")
                .bind(session.id)
                .fetch_one(pool)
                .await?;
        if !exists_any {
            delete_object_best_effort(store, &session.storage_key).await;
        }
        return Err(ApiError::NotFound);
    }

    // FOR SHARE serializes with the archive sweep so the new row inherits the final archive flag.
    let ticket: Option<(bool, Uuid)> =
        match sqlx::query_as("SELECT is_archived, tenant_id FROM tickets WHERE id = $1 FOR SHARE")
            .bind(session.ticket_id)
            .fetch_optional(&mut *tx)
            .await
        {
            Ok(row) => row,
            Err(err) => {
                let _ = tx.rollback().await;
                delete_object_best_effort(store, &session.storage_key).await;
                return Err(err.into());
            }
        };
    let Some((is_archived, tenant_id)) = ticket else {
        let _ = tx.rollback().await;
        delete_object_best_effort(store, &session.storage_key).await;
        return Err(ApiError::NotFound);
    };

    let diffs = attachment_added_diffs(
        session.id,
        session.comment_id,
        &session.filename,
        &session.visibility,
        &session.content_type,
        session.expected_size_bytes,
        final_sha256,
    );
    let insert_sql = format!(
        "INSERT INTO ticket_attachments (
             id, ticket_id, comment_id, uploaded_by, visibility, filename,
             content_type, size_bytes, storage_key, sha256, is_archived, tenant_id
         )
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12)
         RETURNING {ATTACHMENT_COLUMNS}"
    );
    let record: TicketAttachmentRecord = match sqlx::query_as(&insert_sql)
        .bind(session.id)
        .bind(session.ticket_id)
        .bind(session.comment_id)
        .bind(actor_id)
        .bind(&session.visibility)
        .bind(&session.filename)
        .bind(&session.content_type)
        .bind(session.expected_size_bytes)
        .bind(&session.storage_key)
        .bind(final_sha256)
        .bind(is_archived)
        .bind(tenant_id)
        .fetch_one(&mut *tx)
        .await
    {
        Ok(record) => record,
        Err(err) => {
            let _ = tx.rollback().await;
            delete_object_best_effort(store, &session.storage_key).await;
            return Err(err.into());
        }
    };

    let audit_result = crate::tickets::insert_ticket_audit_log(
        &mut tx,
        session.ticket_id,
        actor_id,
        "attachment_added",
        &diffs,
        Some(request_id),
    )
    .await;
    if let Err(err) = audit_result {
        let _ = tx.rollback().await;
        delete_object_best_effort(store, &session.storage_key).await;
        return Err(err.into());
    }

    if let Err(err) = tx.commit().await {
        delete_object_best_effort(store, &session.storage_key).await;
        return Err(err.into());
    }

    Ok(record)
}

async fn abort_upload_inner(
    state: &AppState,
    upload_id: Uuid,
    actor_id: Uuid,
    workspace: &str,
) -> Result<StatusCode, ApiError> {
    let store = storage(state)?;
    let (storage_key, multipart_upload_id) =
        delete_session_row(&state.pool, upload_id, actor_id, workspace)
            .await?
            .ok_or(ApiError::NotFound)?;
    abort_multipart_best_effort(store, &storage_key, &multipart_upload_id).await;
    Ok(StatusCode::NO_CONTENT)
}

async fn load_active_session(
    pool: &PgPool,
    upload_id: Uuid,
    actor_id: Uuid,
    workspace: &str,
) -> Result<Option<UploadSessionRow>, sqlx::Error> {
    let sql = format!(
        "SELECT {SESSION_FULL_COLUMNS}
         FROM attachment_upload_sessions
         WHERE id = $1
           AND uploaded_by = $2
           AND workspace = $3
           AND expires_at > NOW()"
    );
    sqlx::query_as(&sql)
        .bind(upload_id)
        .bind(actor_id)
        .bind(workspace)
        .fetch_optional(pool)
        .await
}

async fn delete_session_row(
    pool: &PgPool,
    upload_id: Uuid,
    actor_id: Uuid,
    workspace: &str,
) -> Result<Option<(String, String)>, sqlx::Error> {
    sqlx::query_as(
        "DELETE FROM attachment_upload_sessions
         WHERE id = $1 AND uploaded_by = $2 AND workspace = $3
         RETURNING storage_key, multipart_upload_id",
    )
    .bind(upload_id)
    .bind(actor_id)
    .bind(workspace)
    .fetch_optional(pool)
    .await
}

async fn fetch_existing_attachment(
    pool: &PgPool,
    upload_id: Uuid,
    actor_id: Uuid,
    workspace: &str,
) -> Result<Option<TicketAttachmentRecord>, sqlx::Error> {
    let sql = if workspace == WORKSPACE_PORTAL {
        format!(
            "SELECT {ATTACHMENT_COLUMNS}
             FROM ticket_attachments
             WHERE id = $1
               AND uploaded_by = $2
               AND visibility = 'public'
               AND comment_id IS NULL
               AND ticket_id IN (
                   SELECT id FROM tickets
                   WHERE {}
               )",
            portal_access_predicate("tickets", 2)
        )
    } else {
        format!(
            "SELECT {ATTACHMENT_COLUMNS}
             FROM ticket_attachments
             WHERE id = $1 AND uploaded_by = $2"
        )
    };
    sqlx::query_as(&sql)
        .bind(upload_id)
        .bind(actor_id)
        .fetch_optional(pool)
        .await
}

fn expected_part_len(session: &UploadSessionRow, part_number: i32) -> Result<usize, ApiError> {
    let len = if part_number < session.total_parts {
        i64::from(session.part_size_bytes)
    } else {
        let prior_bytes = i64::from(part_number - 1)
            .checked_mul(i64::from(session.part_size_bytes))
            .ok_or_else(|| ApiError::Internal(anyhow::anyhow!("part offset overflow")))?;
        session
            .expected_size_bytes
            .checked_sub(prior_bytes)
            .ok_or_else(|| ApiError::Internal(anyhow::anyhow!("part length underflow")))?
    };
    usize::try_from(len)
        .map_err(|_| ApiError::Internal(anyhow::anyhow!("part length does not fit usize")))
}

async fn read_part_body(
    body: &mut Body,
    expected_len: usize,
    max_bytes: u64,
    idle_timeout: Duration,
    total_timeout: Duration,
) -> Result<Bytes, ApiError> {
    let limit = usize::try_from(max_bytes).unwrap_or(usize::MAX);
    let mut buf = BytesMut::with_capacity(expected_len.min(limit));
    let deadline = tokio::time::Instant::now() + total_timeout;

    while let Some(chunk) = next_chunk(body, deadline, idle_timeout).await? {
        if buf.len().saturating_add(chunk.len()) > limit {
            return Err(ApiError::PayloadTooLarge(format!(
                "part exceeds the {max_bytes}-byte limit"
            )));
        }
        buf.extend_from_slice(&chunk);
    }
    Ok(buf.freeze())
}

/// Wait for the next bytes of `body`; `None` at its end.
async fn next_chunk(
    body: &mut Body,
    deadline: tokio::time::Instant,
    idle_timeout: Duration,
) -> Result<Option<Bytes>, ApiError> {
    loop {
        let now = tokio::time::Instant::now();
        let Some(remaining) = deadline.checked_duration_since(now) else {
            return Err(ApiError::RequestTimeout(
                "attachment part upload exceeded the total time limit".to_string(),
            ));
        };
        let step_timeout = remaining.min(idle_timeout);
        let next_frame = tokio::time::timeout(
            step_timeout,
            std::future::poll_fn(|cx| Pin::new(&mut *body).poll_frame(cx)),
        )
        .await;
        let frame_result = match next_frame {
            Ok(Some(res)) => res,
            Ok(None) => return Ok(None),
            Err(_) => {
                let msg = if tokio::time::Instant::now() >= deadline {
                    "attachment part upload exceeded the total time limit"
                } else {
                    "attachment part upload timed out waiting for data"
                };
                return Err(ApiError::RequestTimeout(msg.to_string()));
            }
        };
        let frame = frame_result.map_err(|err| ApiError::Validation(err.to_string()))?;
        if let Ok(chunk) = frame.into_data() {
            return Ok(Some(chunk));
        }
    }
}

fn parse_part_ids(raw: &Value, total_parts: i32) -> Result<Vec<PartId>, ApiError> {
    let etags: Vec<String> = serde_json::from_value(raw.clone())
        .map_err(|err| ApiError::Internal(anyhow::anyhow!("invalid stored part_etags: {err}")))?;
    if etags.len() != total_parts as usize {
        return Err(ApiError::Validation(
            "upload is incomplete; upload all parts before completing".to_string(),
        ));
    }
    Ok(etags
        .into_iter()
        .map(|content_id| PartId { content_id })
        .collect())
}

async fn abort_multipart_best_effort(
    store: &Arc<dyn AttachmentStore>,
    storage_key: &str,
    multipart_upload_id: &String,
) {
    if let Err(err) = store
        .abort_multipart(&StorePath::from(storage_key), multipart_upload_id)
        .await
    {
        tracing::warn!(
            error = ?err,
            storage_key,
            multipart_upload_id,
            "failed to abort multipart attachment upload"
        );
    }
}
