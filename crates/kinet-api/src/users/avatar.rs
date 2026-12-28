//! Self-service custom avatar image upload, retrieval, and removal endpoints.
//!
//! Custom avatars are stored directly in PostgreSQL (`user_avatars`) so profile
//! images remain available even when S3 attachment object storage is not configured.

use axum::extract::{DefaultBodyLimit, Multipart, Path, State};
use axum::http::{header, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, put};
use axum::Router;
use chrono::{DateTime, Utc};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::auth::routes::UserProfileResponse;
use crate::auth::{AuthUser, AvatarStyle, Role};
use crate::error::{ApiError, ErrorResponse};
use crate::portal::routes::portal_access_predicate;
use crate::response::{ApiOk, ApiResponse};
use crate::AppState;

/// Maximum accepted custom avatar image size in bytes (2 MiB).
pub const MAX_AVATAR_BYTES: usize = 2 * 1024 * 1024;

/// Multipart boundary and header allowance added on top of [`MAX_AVATAR_BYTES`].
const MULTIPART_OVERHEAD_BYTES: usize = 64 * 1024;

/// `multipart/form-data` payload accepted by `PUT /api/v1/auth/me/avatar` (OpenAPI only).
#[derive(Debug, ToSchema)]
#[allow(dead_code)]
pub struct AvatarUploadForm {
    /// Image file (`image/png`, `image/jpeg`, `image/webp`, or `image/gif`, up to 2 MiB).
    #[schema(value_type = String, format = Binary)]
    pub file: String,
}

#[derive(Debug, sqlx::FromRow)]
struct UserProfileRow {
    id: Uuid,
    display_name: String,
    email: String,
    role: String,
    is_active: bool,
    email_verified_at: Option<DateTime<Utc>>,
    avatar_style: String,
    avatar_updated_at: Option<DateTime<Utc>>,
}

impl UserProfileRow {
    fn into_response(self) -> Result<UserProfileResponse, ApiError> {
        let role = Role::parse(&self.role)?;
        let avatar_style = AvatarStyle::parse(&self.avatar_style)?;
        Ok(UserProfileResponse {
            id: self.id,
            display_name: self.display_name,
            email: self.email,
            role: role.as_str(),
            is_active: self.is_active,
            email_verified: self.email_verified_at.is_some(),
            email_verified_at: self.email_verified_at,
            avatar_style: avatar_style.as_str(),
            avatar_updated_at: self.avatar_updated_at,
        })
    }
}

#[derive(Debug, sqlx::FromRow)]
struct StoredAvatarRow {
    content_type: String,
    data: Vec<u8>,
}

/// Build the router for custom user avatar upload, removal, and download endpoints.
pub fn router() -> Router<AppState> {
    let upload_route = Router::new()
        .route(
            "/api/v1/auth/me/avatar",
            put(upload_my_avatar).delete(delete_my_avatar),
        )
        .layer(DefaultBodyLimit::max(
            MAX_AVATAR_BYTES + MULTIPART_OVERHEAD_BYTES,
        ));

    let download_route = Router::new().route("/api/v1/users/{id}/avatar", get(get_user_avatar));

    Router::new().merge(upload_route).merge(download_route)
}

/// Detect an allowed raster image MIME type from its magic-byte signature.
pub fn sniff_avatar_content_type(data: &[u8]) -> Option<&'static str> {
    if data.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Some("image/png");
    }
    if data.starts_with(b"\xff\xd8\xff") {
        return Some("image/jpeg");
    }
    if data.starts_with(b"GIF87a") || data.starts_with(b"GIF89a") {
        return Some("image/gif");
    }
    if data.len() >= 12 && &data[0..4] == b"RIFF" && &data[8..12] == b"WEBP" {
        return Some("image/webp");
    }
    None
}

fn normalize_declared_content_type(raw: Option<&str>) -> Option<String> {
    let normalized = raw?.split(';').next()?.trim().to_ascii_lowercase();
    if normalized.is_empty() || normalized == "application/octet-stream" {
        None
    } else {
        Some(normalized)
    }
}

/// Validate avatar image bytes against size limits, allowed MIME types, and magic-byte signatures.
pub fn validate_avatar_upload(
    declared_content_type: Option<&str>,
    data: &[u8],
) -> Result<&'static str, ApiError> {
    if data.is_empty() {
        return Err(ApiError::Validation("image file must not be empty".into()));
    }
    if data.len() > MAX_AVATAR_BYTES {
        return Err(ApiError::PayloadTooLarge(format!(
            "image exceeds the {} MiB size limit",
            MAX_AVATAR_BYTES / (1024 * 1024)
        )));
    }

    let sniffed = sniff_avatar_content_type(data).ok_or_else(|| {
        ApiError::Validation(
            "unsupported image format; expected PNG, JPEG, WebP, or GIF".to_string(),
        )
    })?;

    if let Some(declared) = normalize_declared_content_type(declared_content_type) {
        let canonical = if declared == "image/jpg" {
            "image/jpeg"
        } else {
            declared.as_str()
        };
        if canonical != sniffed {
            return Err(ApiError::Validation(format!(
                "image bytes ({sniffed}) do not match declared content type '{declared}'"
            )));
        }
    }

    Ok(sniffed)
}

/// Upload or replace the authenticated user's custom avatar image.
#[utoipa::path(
    put,
    path = "/api/v1/auth/me/avatar",
    operation_id = "auth_upload_my_avatar",
    tag = "auth",
    security(("bearer_auth" = [])),
    request_body(content = AvatarUploadForm, content_type = "multipart/form-data"),
    responses(
        (status = 200, description = "Updated authenticated user profile with new avatar timestamp", body = ApiResponse<UserProfileResponse>),
        (status = 400, description = "Missing, empty, unsupported, or mismatched image file", body = ErrorResponse),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
        (status = 403, description = "Account is inactive", body = ErrorResponse),
        (status = 413, description = "Image exceeds the 2 MiB size limit", body = ErrorResponse),
    )
)]
pub async fn upload_my_avatar(
    State(state): State<AppState>,
    auth: AuthUser,
    multipart: Multipart,
) -> Result<impl IntoResponse, ApiError> {
    let (declared_type, data) = read_avatar_file(multipart).await?;
    let content_type = validate_avatar_upload(declared_type.as_deref(), &data)?;

    let mut tx = state.pool.begin().await?;
    let is_active: Option<bool> =
        sqlx::query_scalar("SELECT is_active FROM users WHERE id = $1 FOR UPDATE")
            .bind(auth.user_id)
            .fetch_optional(&mut *tx)
            .await?;
    match is_active {
        Some(true) => {}
        Some(false) => return Err(ApiError::Forbidden),
        None => return Err(ApiError::Unauthorized),
    }

    sqlx::query(
        "INSERT INTO user_avatars (user_id, content_type, data, created_at, updated_at)
         VALUES ($1, $2, $3, NOW(), NOW())
         ON CONFLICT (user_id) DO UPDATE
         SET content_type = EXCLUDED.content_type,
             data = EXCLUDED.data,
             updated_at = NOW()",
    )
    .bind(auth.user_id)
    .bind(content_type)
    .bind(&data)
    .execute(&mut *tx)
    .await?;

    let updated: UserProfileRow = sqlx::query_as(
        "UPDATE users
         SET avatar_updated_at = NOW(),
             updated_at = NOW()
         WHERE id = $1
         RETURNING id, display_name, email, role, is_active, email_verified_at, avatar_style, avatar_updated_at",
    )
    .bind(auth.user_id)
    .fetch_one(&mut *tx)
    .await?;

    tx.commit().await?;
    Ok(ApiOk(updated.into_response()?))
}

/// Remove the authenticated user's custom avatar image, reverting to their generated avatar.
#[utoipa::path(
    delete,
    path = "/api/v1/auth/me/avatar",
    operation_id = "auth_delete_my_avatar",
    tag = "auth",
    security(("bearer_auth" = [])),
    responses(
        (status = 200, description = "Updated authenticated user profile with cleared avatar timestamp", body = ApiResponse<UserProfileResponse>),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
        (status = 403, description = "Account is inactive", body = ErrorResponse),
    )
)]
pub async fn delete_my_avatar(
    State(state): State<AppState>,
    auth: AuthUser,
) -> Result<impl IntoResponse, ApiError> {
    let mut tx = state.pool.begin().await?;
    let is_active: Option<bool> =
        sqlx::query_scalar("SELECT is_active FROM users WHERE id = $1 FOR UPDATE")
            .bind(auth.user_id)
            .fetch_optional(&mut *tx)
            .await?;
    match is_active {
        Some(true) => {}
        Some(false) => return Err(ApiError::Forbidden),
        None => return Err(ApiError::Unauthorized),
    }

    sqlx::query("DELETE FROM user_avatars WHERE user_id = $1")
        .bind(auth.user_id)
        .execute(&mut *tx)
        .await?;

    let updated: UserProfileRow = sqlx::query_as(
        "UPDATE users
         SET avatar_updated_at = NULL,
             updated_at = NOW()
         WHERE id = $1
         RETURNING id, display_name, email, role, is_active, email_verified_at, avatar_style, avatar_updated_at",
    )
    .bind(auth.user_id)
    .fetch_one(&mut *tx)
    .await?;

    tx.commit().await?;
    Ok(ApiOk(updated.into_response()?))
}

/// Fetch a user's custom avatar image bytes, or `404` when none is stored or inaccessible.
#[utoipa::path(
    get,
    path = "/api/v1/users/{id}/avatar",
    operation_id = "users_get_avatar",
    tag = "users",
    security(("bearer_auth" = [])),
    params(
        ("id" = Uuid, Path, description = "User UUID")
    ),
    responses(
        (status = 200, description = "Custom avatar image bytes", content_type = "image/png", body = String),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
        (status = 404, description = "User has no custom avatar or is not visible to caller", body = ErrorResponse),
    )
)]
pub async fn get_user_avatar(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(target_user_id): Path<Uuid>,
) -> Result<Response, ApiError> {
    let is_super_admin = auth.role == Role::SuperAdmin;
    if !auth.role.is_workbench_role() && !is_super_admin && auth.user_id != target_user_id {
        let visible_sql = format!(
            "SELECT EXISTS (
                 SELECT 1
                 FROM ticket_comments c
                 JOIN tickets t ON t.id = c.ticket_id
                 WHERE c.author_id = $1
                   AND c.visibility = 'public'
                   AND {}
             )",
            portal_access_predicate("t", 2)
        );
        let visible: bool = sqlx::query_scalar(&visible_sql)
            .bind(target_user_id)
            .bind(auth.user_id)
            .fetch_one(&state.pool)
            .await?;
        if !visible {
            return Err(ApiError::NotFound);
        }
    }

    let avatar: StoredAvatarRow = sqlx::query_as(
        "SELECT a.content_type, a.data
             FROM user_avatars a
             JOIN users u ON u.id = a.user_id
             WHERE a.user_id = $1 AND (u.tenant_id = $2 OR $3)",
    )
    .bind(target_user_id)
    .bind(auth.tenant_id)
    .bind(is_super_admin)
    .fetch_optional(&state.pool)
    .await?
    .ok_or(ApiError::NotFound)?;

    let content_type = HeaderValue::from_str(&avatar.content_type)
        .unwrap_or_else(|_| HeaderValue::from_static("application/octet-stream"));

    Ok((
        StatusCode::OK,
        [
            (header::CONTENT_TYPE, content_type),
            (
                header::CACHE_CONTROL,
                HeaderValue::from_static("private, max-age=300"),
            ),
            (
                header::X_CONTENT_TYPE_OPTIONS,
                HeaderValue::from_static("nosniff"),
            ),
            (
                header::CONTENT_DISPOSITION,
                HeaderValue::from_static("inline"),
            ),
        ],
        avatar.data,
    )
        .into_response())
}

async fn read_avatar_file(mut multipart: Multipart) -> Result<(Option<String>, Vec<u8>), ApiError> {
    while let Some(mut field) = multipart.next_field().await.map_err(multipart_error)? {
        if field.name() != Some("file") {
            continue;
        }
        let declared_type = field.content_type().map(ToString::to_string);
        let mut data = Vec::new();
        while let Some(chunk) = field.chunk().await.map_err(multipart_error)? {
            if data.len().saturating_add(chunk.len()) > MAX_AVATAR_BYTES {
                return Err(ApiError::PayloadTooLarge(format!(
                    "image exceeds the {} MiB size limit",
                    MAX_AVATAR_BYTES / (1024 * 1024)
                )));
            }
            data.extend_from_slice(&chunk);
        }
        return Ok((declared_type, data));
    }

    Err(ApiError::Validation("'file' is required".to_string()))
}

fn multipart_error(err: axum::extract::multipart::MultipartError) -> ApiError {
    if err.status() == StatusCode::PAYLOAD_TOO_LARGE {
        ApiError::PayloadTooLarge(format!(
            "image exceeds the {} MiB size limit",
            MAX_AVATAR_BYTES / (1024 * 1024)
        ))
    } else {
        ApiError::Validation(err.body_text())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sniffs_supported_image_signatures() {
        assert_eq!(
            sniff_avatar_content_type(b"\x89PNG\r\n\x1a\nrest"),
            Some("image/png")
        );
        assert_eq!(
            sniff_avatar_content_type(b"\xff\xd8\xff\xe0jpeg"),
            Some("image/jpeg")
        );
        assert_eq!(
            sniff_avatar_content_type(b"GIF89a\x01\x00"),
            Some("image/gif")
        );
        assert_eq!(
            sniff_avatar_content_type(b"RIFF\x24\x00\x00\x00WEBPVP8 "),
            Some("image/webp")
        );
        assert_eq!(sniff_avatar_content_type(b"<svg></svg>"), None);
    }

    #[test]
    fn validates_avatar_upload_type_size_and_mismatch() {
        let png = b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR";
        assert_eq!(
            validate_avatar_upload(Some("image/png"), png).unwrap(),
            "image/png"
        );
        assert_eq!(validate_avatar_upload(None, png).unwrap(), "image/png");
        assert!(matches!(
            validate_avatar_upload(Some("image/jpeg"), png),
            Err(ApiError::Validation(_))
        ));
        assert!(matches!(
            validate_avatar_upload(Some("image/svg+xml"), b"<svg/>"),
            Err(ApiError::Validation(_))
        ));
        assert!(matches!(
            validate_avatar_upload(Some("image/png"), b""),
            Err(ApiError::Validation(_))
        ));

        let oversized = vec![0u8; MAX_AVATAR_BYTES + 1];
        assert!(matches!(
            validate_avatar_upload(Some("image/png"), &oversized),
            Err(ApiError::PayloadTooLarge(_))
        ));
    }
}
