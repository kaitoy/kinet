//! Ticket and comment file attachments backed by S3-compatible object storage.
//!
//! Binary payloads are streamed through `kinet-api` (no presigned URLs) so every download is
//! RBAC-checked on a single origin; only metadata lives in PostgreSQL and syncs via PowerSync.

use std::sync::Arc;

use axum::body::Body;
use axum::extract::{DefaultBodyLimit, Multipart, Path, State};
use axum::http::{header, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post};
use axum::{Extension, Json, Router};
use bytes::Bytes;
use chrono::{DateTime, Utc};
use object_store::aws::AmazonS3Builder;
use object_store::path::Path as StorePath;
use object_store::{ObjectStore, ObjectStoreExt, PutPayload};
use serde::Serialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use sqlx::PgPool;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::auth::{AuthUser, OperatorUser, RequesterUser};
use crate::config::StorageConfig;
use crate::domain::comment::CommentVisibility;
use crate::domain::TicketType;
use crate::error::{ApiError, ErrorResponse};
use crate::response::RequestContext;
use crate::schema::TicketSchemaSnapshot;
use crate::tickets::insert_ticket_audit_log;
use crate::AppState;

/// Metadata columns returned to clients (`storage_key` stays server-side).
pub(crate) const ATTACHMENT_COLUMNS: &str = "id, ticket_id, comment_id, uploaded_by, visibility, \
     filename, content_type, size_bytes, sha256, is_archived, created_at";

/// Requester-visible attachments: `public`, and not tied to an `internal` comment. The second
/// clause also covers files uploaded while their comment was still in the PowerSync queue.
const REQUESTER_VISIBLE_FILTER: &str = "visibility = 'public' AND NOT EXISTS (
    SELECT 1 FROM ticket_comments c
    WHERE c.id = ticket_attachments.comment_id AND c.visibility = 'internal'
)";

/// Allowance for multipart boundaries and the non-file form fields on top of the file limit.
const MULTIPART_OVERHEAD_BYTES: u64 = 64 * 1024;

/// Raster image types served `inline` (for thumbnails); everything else downloads as a file.
const INLINE_IMAGE_TYPES: &[&str] = &["image/png", "image/jpeg", "image/gif", "image/webp"];

/// Active-content MIME types that are never accepted.
const BLOCKED_CONTENT_TYPES: &[&str] = &[
    "text/html",
    "application/xhtml+xml",
    "image/svg+xml",
    "text/javascript",
    "application/javascript",
    "application/ecmascript",
    "text/ecmascript",
    "application/x-msdownload",
    "application/x-msdos-program",
    "application/x-msi",
    "application/x-sh",
    "application/x-csh",
    "application/x-executable",
    "application/java-archive",
    "application/x-httpd-php",
    "application/hta",
];

/// File extensions that are never accepted, regardless of the declared MIME type.
const BLOCKED_EXTENSIONS: &[&str] = &[
    "html", "htm", "xhtml", "shtml", "svg", "svgz", "js", "mjs", "exe", "dll", "com", "bat", "cmd",
    "msi", "scr", "ps1", "vbs", "jar", "sh", "hta", "php",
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

/// Attachment feature availability returned by `GET /api/v1/attachments/settings`.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct AttachmentSettingsResponse {
    /// Whether object storage is configured and attachments can be uploaded.
    pub enabled: bool,
    /// Maximum accepted file size in bytes.
    pub max_bytes: u64,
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
    data: Bytes,
}

/// Build the router for operator and portal attachment upload, download, and removal endpoints.
pub fn router(max_bytes: u64) -> Router<AppState> {
    let body_limit =
        usize::try_from(max_bytes.saturating_add(MULTIPART_OVERHEAD_BYTES)).unwrap_or(usize::MAX);
    Router::new()
        .route("/api/v1/attachments/settings", get(get_settings))
        .route(
            "/api/v1/tickets/{id}/attachments",
            post(upload_ticket_attachment),
        )
        .route("/api/v1/attachments/{id}", delete(delete_attachment))
        .route(
            "/api/v1/attachments/{id}/download",
            get(download_attachment),
        )
        .route(
            "/api/v1/portal/tickets/{id}/attachments",
            post(portal_upload_attachment),
        )
        .route(
            "/api/v1/portal/tickets/{id}/attachments/{attachment_id}/download",
            get(portal_download_attachment),
        )
        .layer(DefaultBodyLimit::max(body_limit))
}

/// Build an S3-compatible object store (AWS S3, MinIO, Cloudflare R2, ...) from configuration.
///
/// Credentials not set in `StorageConfig` fall back to the standard `AWS_*` environment
/// variables and instance metadata.
pub fn build_object_store(cfg: &StorageConfig) -> anyhow::Result<Arc<dyn ObjectStore>> {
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

/// List a ticket's attachments oldest-first, optionally restricted to requester-visible ones.
pub(crate) async fn list_ticket_attachments(
    pool: &PgPool,
    ticket_id: Uuid,
    public_only: bool,
) -> Result<Vec<TicketAttachmentRecord>, sqlx::Error> {
    let sql = format!(
        "SELECT {ATTACHMENT_COLUMNS}
         FROM ticket_attachments
         WHERE ticket_id = $1
           AND ($2 = FALSE OR ({REQUESTER_VISIBLE_FILTER}))
         ORDER BY created_at ASC, id ASC"
    );
    sqlx::query_as(&sql)
        .bind(ticket_id)
        .bind(public_only)
        .fetch_all(pool)
        .await
}

/// Report whether attachment storage is configured and the maximum upload size.
#[utoipa::path(
    get,
    path = "/api/v1/attachments/settings",
    operation_id = "attachments_get_settings",
    tag = "attachments",
    security(("bearer_auth" = [])),
    responses(
        (status = 200, description = "Attachment feature availability", body = AttachmentSettingsResponse),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
    )
)]
pub async fn get_settings(State(state): State<AppState>, _user: AuthUser) -> impl IntoResponse {
    Json(AttachmentSettingsResponse {
        enabled: state.storage.is_some(),
        max_bytes: state.config.attachment_max_bytes,
    })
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
        (status = 201, description = "Stored attachment metadata", body = TicketAttachmentRecord),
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
    let form = read_upload_form(multipart, state.config.attachment_max_bytes).await?;
    let visibility = CommentVisibility::parse(
        form.visibility
            .as_deref()
            .map(str::trim)
            .ok_or_else(|| ApiError::Validation("'visibility' is required".to_string()))?,
    )?;

    let ticket_exists: bool =
        sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM tickets WHERE id = $1)")
            .bind(ticket_id)
            .fetch_one(&state.pool)
            .await?;
    if !ticket_exists {
        return Err(ApiError::NotFound);
    }
    if let Some(comment_id) = form.comment_id {
        // The comment may still be in the operator's PowerSync upload queue; validate it only if known.
        let comment: Option<(Uuid, String)> =
            sqlx::query_as("SELECT ticket_id, visibility FROM ticket_comments WHERE id = $1")
                .bind(comment_id)
                .fetch_optional(&state.pool)
                .await?;
        if let Some((owner, comment_visibility)) = comment {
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
    }

    let record = store_attachment(
        &state.pool,
        store,
        ticket_id,
        operator.user_id,
        visibility,
        form,
        &ctx.request_id,
    )
    .await?;
    Ok((StatusCode::CREATED, Json(record)))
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
        (status = 201, description = "Stored public attachment metadata", body = TicketAttachmentRecord),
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
    let mut form = read_upload_form(multipart, state.config.attachment_max_bytes).await?;
    // Requesters can only attach public, ticket-level files.
    form.comment_id = None;

    let row: Option<(String, String)> = sqlx::query_as(
        "SELECT ticket_type, status
         FROM tickets
         WHERE id = $1
           AND requester_id = $2
           AND ticket_type IN ('inquiry', 'request')",
    )
    .bind(ticket_id)
    .bind(requester.user_id)
    .fetch_optional(&state.pool)
    .await?;
    let (ticket_type, status) = row.ok_or(ApiError::NotFound)?;
    let schema = TicketSchemaSnapshot::load(&state.pool).await?;
    if schema.is_closed_status(TicketType::parse(&ticket_type)?, &status) {
        return Err(ApiError::Validation(format!(
            "cannot attach files to ticket in closed status '{status}'"
        )));
    }

    let record = store_attachment(
        &state.pool,
        store,
        ticket_id,
        requester.user_id,
        CommentVisibility::Public,
        form,
        &ctx.request_id,
    )
    .await?;
    Ok((StatusCode::CREATED, Json(record)))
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
    _operator: OperatorUser,
    Path(attachment_id): Path<Uuid>,
) -> Result<Response, ApiError> {
    let store = storage(&state)?;
    let sql =
        format!("SELECT {ATTACHMENT_COLUMNS}, storage_key FROM ticket_attachments WHERE id = $1");
    let stored: StoredAttachment = sqlx::query_as(&sql)
        .bind(attachment_id)
        .fetch_optional(&state.pool)
        .await?
        .ok_or(ApiError::NotFound)?;
    file_response(store, stored).await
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
    let sql = format!(
        "SELECT {ATTACHMENT_COLUMNS}, storage_key
         FROM ticket_attachments
         WHERE id = $1
           AND ticket_id = $2
           AND {REQUESTER_VISIBLE_FILTER}
           AND ticket_id IN (
               SELECT id FROM tickets
               WHERE requester_id = $3 AND ticket_type IN ('inquiry', 'request')
           )"
    );
    let stored: StoredAttachment = sqlx::query_as(&sql)
        .bind(attachment_id)
        .bind(ticket_id)
        .bind(requester.user_id)
        .fetch_optional(&state.pool)
        .await?
        .ok_or(ApiError::NotFound)?;
    file_response(store, stored).await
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

    let mut tx = state.pool.begin().await?;
    let sql = format!(
        "DELETE FROM ticket_attachments WHERE id = $1 RETURNING {ATTACHMENT_COLUMNS}, storage_key"
    );
    let stored: StoredAttachment = sqlx::query_as(&sql)
        .bind(attachment_id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(ApiError::NotFound)?;
    insert_ticket_audit_log(
        &mut tx,
        stored.record.ticket_id,
        operator.user_id,
        "attachment_removed",
        &attachment_diffs(&stored.record, false),
        Some(&ctx.request_id),
    )
    .await?;
    tx.commit().await?;

    // ponytail: best-effort object delete; a failure leaves an orphan object (add a GC sweep if it matters).
    delete_object_best_effort(store, &stored.storage_key).await;
    Ok(StatusCode::NO_CONTENT)
}

fn storage(state: &AppState) -> Result<&Arc<dyn ObjectStore>, ApiError> {
    state.storage.as_ref().ok_or_else(|| {
        ApiError::ServiceUnavailable("attachment storage is not configured".to_string())
    })
}

/// Put the bytes into object storage, then insert metadata and the audit row in one transaction.
async fn store_attachment(
    pool: &PgPool,
    store: &Arc<dyn ObjectStore>,
    ticket_id: Uuid,
    actor_id: Uuid,
    visibility: CommentVisibility,
    form: UploadForm,
    request_id: &str,
) -> Result<TicketAttachmentRecord, ApiError> {
    let id = Uuid::now_v7();
    let storage_key = format!("tickets/{ticket_id}/{id}");
    let sha256 = hex::encode(Sha256::digest(&form.data));
    // Bounded by ATTACHMENT_MAX_BYTES in `read_upload_form`.
    let size_bytes = form.data.len() as i64;

    // ponytail: whole file buffered in memory (bounded by ATTACHMENT_MAX_BYTES); stream multipart parts if limits grow.
    store
        .put(
            &StorePath::from(storage_key.as_str()),
            PutPayload::from(form.data),
        )
        .await
        .map_err(|err| ApiError::Internal(anyhow::Error::new(err)))?;

    let inserted = async {
        let mut tx = pool.begin().await?;
        // FOR SHARE serializes with the archive sweep so the new row inherits the final archive flag.
        let is_archived: bool =
            sqlx::query_scalar("SELECT is_archived FROM tickets WHERE id = $1 FOR SHARE")
                .bind(ticket_id)
                .fetch_optional(&mut *tx)
                .await?
                .ok_or(ApiError::NotFound)?;
        let sql = format!(
            "INSERT INTO ticket_attachments (
                 id, ticket_id, comment_id, uploaded_by, visibility, filename,
                 content_type, size_bytes, storage_key, sha256, is_archived
             )
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11)
             RETURNING {ATTACHMENT_COLUMNS}"
        );
        let record: TicketAttachmentRecord = sqlx::query_as(&sql)
            .bind(id)
            .bind(ticket_id)
            .bind(form.comment_id)
            .bind(actor_id)
            .bind(visibility.as_str())
            .bind(&form.filename)
            .bind(&form.content_type)
            .bind(size_bytes)
            .bind(&storage_key)
            .bind(&sha256)
            .bind(is_archived)
            .fetch_one(&mut *tx)
            .await?;
        insert_ticket_audit_log(
            &mut tx,
            ticket_id,
            actor_id,
            "attachment_added",
            &attachment_diffs(&record, true),
            Some(request_id),
        )
        .await?;
        tx.commit().await?;
        Ok::<_, ApiError>(record)
    }
    .await;

    if inserted.is_err() {
        delete_object_best_effort(store, &storage_key).await;
    }
    inserted
}

async fn delete_object_best_effort(store: &Arc<dyn ObjectStore>, storage_key: &str) {
    if let Err(err) = store.delete(&StorePath::from(storage_key)).await {
        tracing::warn!(error = ?err, storage_key, "failed to delete attachment object");
    }
}

fn attachment_diffs(record: &TicketAttachmentRecord, added: bool) -> Value {
    let pair = |value: Value| {
        if added {
            json!({ "before": null, "after": value })
        } else {
            json!({ "before": value, "after": null })
        }
    };
    let mut diffs = json!({
        "attachment_id": pair(json!(record.id)),
        "filename": pair(json!(record.filename)),
        "visibility": pair(json!(record.visibility)),
        "content_type": pair(json!(record.content_type)),
        "size_bytes": pair(json!(record.size_bytes)),
        "sha256": pair(json!(record.sha256)),
    });
    if let Some(comment_id) = record.comment_id {
        diffs["comment_id"] = pair(json!(comment_id));
    }
    diffs
}

async fn read_upload_form(
    mut multipart: Multipart,
    max_bytes: u64,
) -> Result<UploadForm, ApiError> {
    let mut visibility = None;
    let mut comment_id = None;
    let mut file = None;

    while let Some(field) = multipart.next_field().await.map_err(multipart_error)? {
        match field.name() {
            Some("visibility") => {
                visibility = Some(field.text().await.map_err(multipart_error)?);
            }
            Some("comment_id") => {
                let raw = field.text().await.map_err(multipart_error)?;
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
                let data = field.bytes().await.map_err(multipart_error)?;
                file = Some((filename, content_type, data));
            }
            _ => {}
        }
    }

    let (filename, content_type, data) =
        file.ok_or_else(|| ApiError::Validation("'file' is required".to_string()))?;
    if data.is_empty() {
        return Err(ApiError::Validation("'file' must not be empty".to_string()));
    }
    if data.len() as u64 > max_bytes {
        return Err(ApiError::PayloadTooLarge(format!(
            "file exceeds the {max_bytes}-byte limit"
        )));
    }
    validate_file_type(&filename, &content_type)?;

    Ok(UploadForm {
        visibility,
        comment_id,
        filename,
        content_type,
        data,
    })
}

fn multipart_error(err: axum::extract::multipart::MultipartError) -> ApiError {
    if err.status() == StatusCode::PAYLOAD_TOO_LARGE {
        ApiError::PayloadTooLarge("file exceeds the size limit".to_string())
    } else {
        ApiError::Validation(err.body_text())
    }
}

fn validate_file_type(filename: &str, content_type: &str) -> Result<(), ApiError> {
    let extension = filename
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

/// Keep only the base name, drop control characters, and cap the length at 255 characters.
fn sanitize_filename(raw: &str) -> String {
    let base = raw.rsplit(['/', '\\']).next().unwrap_or_default();
    let cleaned: String = base.chars().filter(|c| !c.is_control()).take(255).collect();
    let trimmed = cleaned.trim();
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

async fn file_response(
    store: &Arc<dyn ObjectStore>,
    stored: StoredAttachment,
) -> Result<Response, ApiError> {
    let result = store
        .get(&StorePath::from(stored.storage_key.as_str()))
        .await
        .map_err(|err| match err {
            object_store::Error::NotFound { .. } => ApiError::NotFound,
            other => ApiError::Internal(anyhow::Error::new(other)),
        })?;
    let content_length = HeaderValue::from(result.meta.size);

    let record = stored.record;
    let inline = INLINE_IMAGE_TYPES.contains(&record.content_type.as_str());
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
    }

    #[test]
    fn encodes_content_disposition() {
        assert_eq!(
            content_disposition("attachment", "évidence \"1\".txt"),
            "attachment; filename=\"_vidence _1_.txt\"; filename*=UTF-8''%C3%A9vidence%20%221%22.txt"
        );
    }
}
