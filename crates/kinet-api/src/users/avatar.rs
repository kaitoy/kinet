//! Self-service custom avatar image upload, retrieval, and removal endpoints.
//!
//! Custom avatars are stored directly in PostgreSQL (`user_avatars`) so profile
//! images remain available even when S3 attachment object storage is not configured.
//! Uploaded images are concurrency-limited globally and per user, decoded under
//! strict dimension and allocation limits, rotated according to EXIF orientation,
//! resized to fit within 256x256 pixels, and re-encoded to strip all metadata.

use std::collections::HashSet;
use std::io::Cursor;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::extract::{DefaultBodyLimit, Multipart, Path, State};
use axum::http::{header, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, put};
use axum::Router;
use chrono::{DateTime, Utc};
use image::codecs::jpeg::JpegEncoder;
use image::codecs::png::PngEncoder;
use image::metadata::Orientation;
use image::{
    DynamicImage, ExtendedColorType, ImageDecoder, ImageEncoder, ImageError, ImageFormat,
    ImageReader, Limits,
};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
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

/// Default maximum number of concurrent avatar upload requests across the API process.
pub const DEFAULT_AVATAR_UPLOAD_CONCURRENCY: usize = 4;

/// Maximum accepted input image width or height in pixels before decoding.
pub const MAX_AVATAR_INPUT_DIMENSION: u32 = 4096;

/// Maximum decoded pixel buffer allocation allowed while processing an avatar (32 MiB).
pub const MAX_AVATAR_DECODE_ALLOC_BYTES: u64 = 32 * 1024 * 1024;

/// Maximum width or height in pixels for stored custom avatar images.
pub const MAX_AVATAR_OUTPUT_DIMENSION: u32 = 256;

/// Multipart boundary and header allowance added on top of [`MAX_AVATAR_BYTES`].
const MULTIPART_OVERHEAD_BYTES: usize = 64 * 1024;

/// Maximum time an avatar upload waits for a global concurrency permit before returning 503.
const AVATAR_PERMIT_ACQUIRE_TIMEOUT: Duration = Duration::from_secs(5);

/// Maximum time allowed to finish reading the multipart avatar upload body.
const AVATAR_READ_TIMEOUT: Duration = Duration::from_secs(30);

/// `Retry-After` delay in seconds returned on avatar upload 429/503 throttling responses.
const AVATAR_RETRY_AFTER_SECS: u64 = 5;

/// Quality setting used when re-encoding JPEG avatars.
const AVATAR_JPEG_QUALITY: u8 = 85;

/// `multipart/form-data` payload accepted by `PUT /api/v1/auth/me/avatar` (OpenAPI only).
#[derive(Debug, ToSchema)]
#[allow(dead_code)]
pub struct AvatarUploadForm {
    /// Image file (`image/png`, `image/jpeg`, `image/webp`, or `image/gif`, up to 2 MiB).
    #[schema(value_type = String, format = Binary)]
    pub file: String,
}

/// Global and per-user concurrency limiter for custom avatar uploads.
///
/// Enforces at most one in-flight upload per user account and bounds total
/// concurrent uploads across the process so parallel requests cannot exhaust
/// API memory or database connections.
#[derive(Debug, Clone)]
pub struct AvatarUploadLimiter {
    semaphore: Arc<Semaphore>,
    in_flight_users: Arc<Mutex<HashSet<Uuid>>>,
    acquire_timeout: Duration,
    read_timeout: Duration,
}

impl Default for AvatarUploadLimiter {
    fn default() -> Self {
        Self::new(DEFAULT_AVATAR_UPLOAD_CONCURRENCY)
    }
}

impl AvatarUploadLimiter {
    /// Create a limiter allowing up to `max_concurrent` simultaneous avatar uploads.
    pub fn new(max_concurrent: usize) -> Self {
        Self::with_timeouts(
            max_concurrent,
            AVATAR_PERMIT_ACQUIRE_TIMEOUT,
            AVATAR_READ_TIMEOUT,
        )
    }

    /// Create a limiter with explicit concurrency, permit-wait timeout, and body-read timeout.
    pub fn with_timeouts(
        max_concurrent: usize,
        acquire_timeout: Duration,
        read_timeout: Duration,
    ) -> Self {
        Self {
            semaphore: Arc::new(Semaphore::new(max_concurrent.max(1))),
            in_flight_users: Arc::new(Mutex::new(HashSet::new())),
            acquire_timeout,
            read_timeout,
        }
    }

    /// Return the configured timeout for reading a multipart avatar upload body.
    pub fn read_timeout(&self) -> Duration {
        self.read_timeout
    }

    /// Acquire both the per-user upload slot and a global concurrency permit.
    ///
    /// Both resources are automatically released when the returned [`AvatarUploadPermit`]
    /// is dropped, including on early error returns or cancelled requests.
    pub async fn acquire(
        &self,
        user_id: Uuid,
    ) -> Result<AvatarUploadPermit, AvatarUploadAcquireError> {
        {
            let mut in_flight = self
                .in_flight_users
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if !in_flight.insert(user_id) {
                return Err(AvatarUploadAcquireError::UserAlreadyUploading);
            }
        }

        // Guard ensures the per-user slot is released if semaphore acquisition
        // times out, fails, or is cancelled while awaiting.
        let user_guard = UserUploadSlotGuard {
            in_flight_users: Arc::clone(&self.in_flight_users),
            user_id,
        };

        let permit = tokio::time::timeout(
            self.acquire_timeout,
            Arc::clone(&self.semaphore).acquire_owned(),
        )
        .await
        .map_err(|_| AvatarUploadAcquireError::CapacityExhausted)?
        .map_err(|err| AvatarUploadAcquireError::Internal(anyhow::Error::new(err)))?;

        Ok(AvatarUploadPermit {
            _permit: permit,
            _user_guard: user_guard,
        })
    }
}

/// RAII guard holding both the per-user avatar upload lock and global semaphore permit.
#[derive(Debug)]
pub struct AvatarUploadPermit {
    _permit: OwnedSemaphorePermit,
    _user_guard: UserUploadSlotGuard,
}

#[derive(Debug)]
struct UserUploadSlotGuard {
    in_flight_users: Arc<Mutex<HashSet<Uuid>>>,
    user_id: Uuid,
}

impl Drop for UserUploadSlotGuard {
    fn drop(&mut self) {
        let mut in_flight = self
            .in_flight_users
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        in_flight.remove(&self.user_id);
    }
}

/// Failure modes when acquiring an [`AvatarUploadPermit`].
#[derive(Debug)]
pub enum AvatarUploadAcquireError {
    /// The same user already has an avatar upload in flight.
    UserAlreadyUploading,
    /// All global avatar upload permits remained busy past the acquire timeout.
    CapacityExhausted,
    /// Unexpected internal synchronization error.
    Internal(anyhow::Error),
}

impl AvatarUploadAcquireError {
    /// Convert this acquisition failure into an HTTP error response with `Retry-After` where applicable.
    pub fn into_response(self) -> Response {
        match self {
            Self::UserAlreadyUploading => ApiError::TooManyRequests(
                "another avatar upload is already in progress for this account; please retry"
                    .to_string(),
            )
            .into_response_with_retry_after(AVATAR_RETRY_AFTER_SECS),
            Self::CapacityExhausted => ApiError::ServiceUnavailable(
                "avatar upload capacity temporarily exhausted; please retry".to_string(),
            )
            .into_response_with_retry_after(AVATAR_RETRY_AFTER_SECS),
            Self::Internal(err) => ApiError::Internal(err).into_response(),
        }
    }
}

/// Re-encoded, metadata-free avatar payload produced by [`sanitize_avatar_image`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SanitizedAvatar {
    /// Canonical MIME type of the re-encoded image (`image/jpeg` or `image/png`).
    pub content_type: &'static str,
    /// Clean re-encoded image bytes with all EXIF, GPS, XMP, ICC, and text metadata stripped.
    pub data: Vec<u8>,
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
    totp_enabled: bool,
    totp_enrolled: bool,
    totp_required_by_tenant: bool,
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
            totp_enabled: self.totp_enabled,
            totp_enrolled: self.totp_enrolled,
            totp_required_by_tenant: self.totp_required_by_tenant,
        })
    }
}

#[derive(Debug, sqlx::FromRow)]
struct StoredAvatarRow {
    content_type: String,
    data: Vec<u8>,
    updated_at: DateTime<Utc>,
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

/// Detect a PNG, JPEG, GIF or WebP image from its magic-byte signature and return its MIME type.
///
/// These are the allowed avatar formats and the images the MCP tool `read_attachment` returns.
pub fn sniff_image_content_type(data: &[u8]) -> Option<&'static str> {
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

    let sniffed = sniff_image_content_type(data).ok_or_else(|| {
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

fn image_format_for_mime(mime: &str) -> Result<ImageFormat, ApiError> {
    match mime {
        "image/png" => Ok(ImageFormat::Png),
        "image/jpeg" => Ok(ImageFormat::Jpeg),
        "image/webp" => Ok(ImageFormat::WebP),
        "image/gif" => Ok(ImageFormat::Gif),
        _ => Err(ApiError::Validation(
            "unsupported image format; expected PNG, JPEG, WebP, or GIF".to_string(),
        )),
    }
}

fn avatar_decode_error(err: ImageError) -> ApiError {
    match err {
        ImageError::Limits(_) => ApiError::Validation(
            "image dimensions or memory requirements exceed allowed limits".to_string(),
        ),
        _ => ApiError::Validation("invalid or corrupt image file".to_string()),
    }
}

/// Decode, orient, resize, and re-encode an avatar image to strip all embedded metadata.
///
/// Enforces [`MAX_AVATAR_INPUT_DIMENSION`] and [`MAX_AVATAR_DECODE_ALLOC_BYTES`]
/// before full pixel allocation to guard against decompression bombs, applies any
/// EXIF orientation transform, scales oversized images down to fit within
/// [`MAX_AVATAR_OUTPUT_DIMENSION`] pixels while preserving aspect ratio, and
/// re-encodes JPEGs as clean JPEG and PNG/WebP/GIF images as clean PNG.
pub fn sanitize_avatar_image(
    sniffed_content_type: &str,
    data: &[u8],
) -> Result<SanitizedAvatar, ApiError> {
    let format = image_format_for_mime(sniffed_content_type)?;

    let mut limits = Limits::no_limits();
    limits.max_image_width = Some(MAX_AVATAR_INPUT_DIMENSION);
    limits.max_image_height = Some(MAX_AVATAR_INPUT_DIMENSION);
    limits.max_alloc = Some(MAX_AVATAR_DECODE_ALLOC_BYTES);

    let mut reader = ImageReader::with_format(Cursor::new(data), format);
    reader.limits(limits);

    let mut decoder = reader.into_decoder().map_err(avatar_decode_error)?;
    let (width, height) = decoder.dimensions();
    if width == 0
        || height == 0
        || width > MAX_AVATAR_INPUT_DIMENSION
        || height > MAX_AVATAR_INPUT_DIMENSION
    {
        return Err(ApiError::Validation(format!(
            "image dimensions must be between 1x1 and {MAX_AVATAR_INPUT_DIMENSION}x{MAX_AVATAR_INPUT_DIMENSION} pixels"
        )));
    }
    let rgba_bytes = u64::from(width)
        .saturating_mul(u64::from(height))
        .saturating_mul(4);
    if decoder.total_bytes() > MAX_AVATAR_DECODE_ALLOC_BYTES
        || rgba_bytes > MAX_AVATAR_DECODE_ALLOC_BYTES
    {
        return Err(ApiError::Validation(
            "image dimensions or memory requirements exceed allowed limits".to_string(),
        ));
    }

    let orientation = decoder.orientation().unwrap_or(Orientation::NoTransforms);
    let mut img = DynamicImage::from_decoder(decoder).map_err(avatar_decode_error)?;
    img.apply_orientation(orientation);

    if img.width() > MAX_AVATAR_OUTPUT_DIMENSION || img.height() > MAX_AVATAR_OUTPUT_DIMENSION {
        img = img.thumbnail(MAX_AVATAR_OUTPUT_DIMENSION, MAX_AVATAR_OUTPUT_DIMENSION);
    }

    let mut out = Vec::new();
    match format {
        ImageFormat::Jpeg => {
            let rgb = img.into_rgb8();
            let encoder = JpegEncoder::new_with_quality(&mut out, AVATAR_JPEG_QUALITY);
            encoder
                .write_image(
                    rgb.as_raw(),
                    rgb.width(),
                    rgb.height(),
                    ExtendedColorType::Rgb8,
                )
                .map_err(|err| ApiError::Internal(anyhow::Error::new(err)))?;
            Ok(SanitizedAvatar {
                content_type: "image/jpeg",
                data: out,
            })
        }
        _ => {
            let rgba = img.into_rgba8();
            let encoder = PngEncoder::new(&mut out);
            encoder
                .write_image(
                    rgba.as_raw(),
                    rgba.width(),
                    rgba.height(),
                    ExtendedColorType::Rgba8,
                )
                .map_err(|err| ApiError::Internal(anyhow::Error::new(err)))?;
            Ok(SanitizedAvatar {
                content_type: "image/png",
                data: out,
            })
        }
    }
}

/// Fast-path inspection detecting whether stored avatar bytes may carry EXIF, XMP, ICC,
/// or text/comment metadata (e.g. legacy rows persisted before upload re-encoding).
pub fn avatar_may_contain_metadata(content_type: &str, data: &[u8]) -> bool {
    let detected = sniff_image_content_type(data).unwrap_or(content_type);
    match detected {
        "image/jpeg" if data.starts_with(b"\xff\xd8\xff") => jpeg_has_metadata_segments(data),
        "image/png" if data.starts_with(b"\x89PNG\r\n\x1a\n") => png_has_metadata_chunks(data),
        "image/webp" if data.len() >= 12 && &data[0..4] == b"RIFF" && &data[8..12] == b"WEBP" => {
            webp_has_metadata_chunks(data)
        }
        "image/gif" if data.starts_with(b"GIF87a") || data.starts_with(b"GIF89a") => true,
        _ => false,
    }
}

fn jpeg_has_metadata_segments(data: &[u8]) -> bool {
    let mut i = 2; // Skip SOI (FF D8)
    while i < data.len() {
        while i < data.len() && data[i] != 0xFF {
            i += 1;
        }
        while i < data.len() && data[i] == 0xFF {
            i += 1;
        }
        if i >= data.len() {
            return true;
        }
        let marker = data[i];
        i += 1;

        // Start of Scan or End of Image ends the header segment stream.
        if marker == 0xDA || marker == 0xD9 {
            return false;
        }
        // Standalone markers without length payload (RST0..RST7, SOI, TEM).
        if (0xD0..=0xD8).contains(&marker) || marker == 0x01 {
            continue;
        }
        // APP1..APP15 (EXIF, XMP, ICC, IPTC, etc.) and COM (comment).
        if (0xE1..=0xEF).contains(&marker) || marker == 0xFE {
            return true;
        }
        if i + 2 > data.len() {
            return true;
        }
        let seg_len = u16::from_be_bytes([data[i], data[i + 1]]) as usize;
        if seg_len < 2 || i + seg_len > data.len() {
            return true;
        }
        i += seg_len;
    }
    false
}

fn png_has_metadata_chunks(data: &[u8]) -> bool {
    let mut i = 8; // Skip PNG signature
    while i + 8 <= data.len() {
        let chunk_len =
            u32::from_be_bytes([data[i], data[i + 1], data[i + 2], data[i + 3]]) as usize;
        let chunk_type = &data[i + 4..i + 8];
        if matches!(
            chunk_type,
            b"eXIf" | b"tEXt" | b"zTXt" | b"iTXt" | b"iCCP" | b"tIME"
        ) {
            return true;
        }
        if chunk_type == b"IEND" {
            return false;
        }
        let next = match i.checked_add(12).and_then(|v| v.checked_add(chunk_len)) {
            Some(next) if next <= data.len() => next,
            _ => return false,
        };
        i = next;
    }
    false
}

fn webp_has_metadata_chunks(data: &[u8]) -> bool {
    let mut i = 12; // Skip RIFF + size + WEBP
    while i + 8 <= data.len() {
        let fourcc = &data[i..i + 4];
        let chunk_len =
            u32::from_le_bytes([data[i + 4], data[i + 5], data[i + 6], data[i + 7]]) as usize;
        if matches!(fourcc, b"EXIF" | b"XMP " | b"ICCP") {
            return true;
        }
        let padded = chunk_len.saturating_add(chunk_len & 1);
        let next = match i.checked_add(8).and_then(|v| v.checked_add(padded)) {
            Some(next) if next <= data.len() => next,
            _ => return false,
        };
        i = next;
    }
    false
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
        (status = 400, description = "Missing, empty, unsupported, invalid, or mismatched image file", body = ErrorResponse),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
        (status = 403, description = "Account is inactive", body = ErrorResponse),
        (status = 408, description = "Timed out while reading the avatar upload body", body = ErrorResponse),
        (status = 413, description = "Image exceeds the 2 MiB size limit", body = ErrorResponse),
        (status = 429, description = "Another avatar upload is already in progress for this account", body = ErrorResponse),
        (status = 503, description = "Avatar upload capacity temporarily exhausted", body = ErrorResponse),
    )
)]
pub async fn upload_my_avatar(
    State(state): State<AppState>,
    auth: AuthUser,
    multipart: Multipart,
) -> Result<Response, ApiError> {
    // Acquire per-user and global concurrency permits BEFORE reading the multipart body,
    // and keep holding them until re-encoding and the DB transaction finish.
    let _permit = match state.avatar_uploads.acquire(auth.user_id).await {
        Ok(permit) => permit,
        Err(err) => return Ok(err.into_response()),
    };

    let (declared_type, raw_data) = tokio::time::timeout(
        state.avatar_uploads.read_timeout(),
        read_avatar_file(multipart),
    )
    .await
    .map_err(|_| ApiError::RequestTimeout("timed out while reading avatar upload".to_string()))??;

    let sniffed_type = validate_avatar_upload(declared_type.as_deref(), &raw_data)?;

    let sanitized =
        tokio::task::spawn_blocking(move || sanitize_avatar_image(sniffed_type, &raw_data))
            .await
            .map_err(|err| ApiError::Internal(anyhow::Error::new(err)))??;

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
    .bind(sanitized.content_type)
    .bind(&sanitized.data)
    .execute(&mut *tx)
    .await?;

    let updated: UserProfileRow = sqlx::query_as(
        "UPDATE users
         SET avatar_updated_at = NOW(),
             updated_at = NOW()
         WHERE id = $1
         RETURNING id, display_name, email, role, is_active, email_verified_at, avatar_style, avatar_updated_at,
                   totp_enabled, (totp_secret IS NOT NULL) AS totp_enrolled,
                   COALESCE((SELECT t.require_mfa FROM tenants t WHERE t.id = users.tenant_id), FALSE) AS totp_required_by_tenant",
    )
    .bind(auth.user_id)
    .fetch_one(&mut *tx)
    .await?;

    tx.commit().await?;
    Ok(ApiOk(updated.into_response()?).into_response())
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
         RETURNING id, display_name, email, role, is_active, email_verified_at, avatar_style, avatar_updated_at,
                   totp_enabled, (totp_secret IS NOT NULL) AS totp_enrolled,
                   COALESCE((SELECT t.require_mfa FROM tenants t WHERE t.id = users.tenant_id), FALSE) AS totp_required_by_tenant",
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
        "SELECT a.content_type, a.data, a.updated_at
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

    let (served_content_type, served_data) =
        if avatar_may_contain_metadata(&avatar.content_type, &avatar.data) {
            let sniffed = sniff_image_content_type(&avatar.data)
                .unwrap_or(avatar.content_type.as_str())
                .to_string();
            let raw_data = avatar.data;
            let sanitized =
                tokio::task::spawn_blocking(move || sanitize_avatar_image(&sniffed, &raw_data))
                    .await
                    .map_err(|err| ApiError::Internal(anyhow::Error::new(err)))?;

            match sanitized {
                Ok(clean) => {
                    // Lazily overwrite the legacy unstripped row when unchanged so subsequent
                    // reads skip re-encoding without racing against newer uploads.
                    let _ = sqlx::query(
                        "UPDATE user_avatars
                         SET content_type = $2, data = $3
                         WHERE user_id = $1 AND updated_at = $4",
                    )
                    .bind(target_user_id)
                    .bind(clean.content_type)
                    .bind(&clean.data)
                    .bind(avatar.updated_at)
                    .execute(&state.pool)
                    .await;
                    (clean.content_type.to_string(), clean.data)
                }
                Err(err) => {
                    tracing::warn!(
                        user_id = %target_user_id,
                        error = %err,
                        "refusing to serve corrupt legacy avatar containing unstripped metadata"
                    );
                    return Err(ApiError::NotFound);
                }
            }
        } else {
            (avatar.content_type, avatar.data)
        };

    let content_type = HeaderValue::from_str(&served_content_type)
        .unwrap_or_else(|_| HeaderValue::from_static("application/octet-stream"));

    Ok((
        StatusCode::OK,
        [
            (header::CONTENT_TYPE, content_type),
            (
                header::CACHE_CONTROL,
                HeaderValue::from_static("private, no-store"),
            ),
            (header::VARY, HeaderValue::from_static("Authorization")),
            (
                header::X_CONTENT_TYPE_OPTIONS,
                HeaderValue::from_static("nosniff"),
            ),
            (
                header::CONTENT_DISPOSITION,
                HeaderValue::from_static("inline"),
            ),
        ],
        served_data,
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
    use image::{ImageBuffer, Rgba};

    /// Build a real JPEG containing an EXIF APP1 segment with Orientation = 6 (90 deg CW)
    /// and a GPS/location ASCII marker in ImageDescription.
    fn build_jpeg_with_exif_orientation_and_gps(width: u32, height: u32, secret: &[u8]) -> Vec<u8> {
        let img = ImageBuffer::from_fn(width, height, |x, y| {
            image::Rgb([(x * 40) as u8, (y * 80) as u8, 128u8])
        });
        let mut clean_jpeg = Vec::new();
        JpegEncoder::new_with_quality(&mut clean_jpeg, 90)
            .write_image(img.as_raw(), width, height, ExtendedColorType::Rgb8)
            .expect("encode base jpeg");
        assert!(clean_jpeg.starts_with(b"\xff\xd8"));

        // Minimal little-endian TIFF header + IFD0 with 2 entries:
        //   0x010E ImageDescription (ASCII containing secret GPS string)
        //   0x0112 Orientation (SHORT = 6, Rotate 90 CW)
        let mut tiff = Vec::new();
        tiff.extend_from_slice(b"II"); // little-endian
        tiff.extend_from_slice(&42u16.to_le_bytes());
        tiff.extend_from_slice(&8u32.to_le_bytes()); // IFD0 offset

        let mut desc = secret.to_vec();
        desc.push(0); // NUL terminator
        let desc_offset: u32 = 8 + 2 + (2 * 12) + 4; // header + count + 2 entries + next_ifd

        tiff.extend_from_slice(&2u16.to_le_bytes()); // 2 entries
                                                     // Entry 1: ImageDescription (0x010E), ASCII (2), count, offset
        tiff.extend_from_slice(&0x010Eu16.to_le_bytes());
        tiff.extend_from_slice(&2u16.to_le_bytes());
        tiff.extend_from_slice(&(desc.len() as u32).to_le_bytes());
        tiff.extend_from_slice(&desc_offset.to_le_bytes());
        // Entry 2: Orientation (0x0112), SHORT (3), count=1, value=6 (Rotate 90 CW)
        tiff.extend_from_slice(&0x0112u16.to_le_bytes());
        tiff.extend_from_slice(&3u16.to_le_bytes());
        tiff.extend_from_slice(&1u32.to_le_bytes());
        tiff.extend_from_slice(&6u16.to_le_bytes());
        tiff.extend_from_slice(&0u16.to_le_bytes());
        // Next IFD offset = 0
        tiff.extend_from_slice(&0u32.to_le_bytes());
        // ImageDescription bytes
        tiff.extend_from_slice(&desc);

        let mut app1_payload = b"Exif\0\0".to_vec();
        app1_payload.extend_from_slice(&tiff);
        let seg_len = (app1_payload.len() + 2) as u16;

        let mut out = Vec::with_capacity(clean_jpeg.len() + app1_payload.len() + 4);
        out.extend_from_slice(&clean_jpeg[..2]); // SOI
        out.extend_from_slice(&[0xFF, 0xE1]); // APP1 marker
        out.extend_from_slice(&seg_len.to_be_bytes());
        out.extend_from_slice(&app1_payload);
        out.extend_from_slice(&clean_jpeg[2..]);
        out
    }

    fn build_png(width: u32, height: u32) -> Vec<u8> {
        let img = ImageBuffer::from_fn(width, height, |x, y| {
            Rgba([(x % 256) as u8, (y % 256) as u8, 64, 255])
        });
        let mut out = Vec::new();
        PngEncoder::new(&mut out)
            .write_image(img.as_raw(), width, height, ExtendedColorType::Rgba8)
            .expect("encode png");
        out
    }

    fn inject_png_text_chunk(png: &[u8], chunk_type: &[u8; 4], payload: &[u8]) -> Vec<u8> {
        // Insert immediately before the trailing 12-byte IEND chunk.
        let iend_pos = png.len() - 12;
        assert_eq!(&png[iend_pos + 4..iend_pos + 8], b"IEND");

        let mut out = Vec::with_capacity(png.len() + payload.len() + 12);
        out.extend_from_slice(&png[..iend_pos]);
        out.extend_from_slice(&(payload.len() as u32).to_be_bytes());
        out.extend_from_slice(chunk_type);
        out.extend_from_slice(payload);
        // CRC32 over chunk_type + payload
        let crc = crc32_ieee(chunk_type, payload);
        out.extend_from_slice(&crc.to_be_bytes());
        out.extend_from_slice(&png[iend_pos..]);
        out
    }

    fn crc32_ieee(chunk_type: &[u8; 4], payload: &[u8]) -> u32 {
        let mut crc: u32 = 0xFFFF_FFFF;
        for &byte in chunk_type.iter().chain(payload.iter()) {
            crc ^= u32::from(byte);
            for _ in 0..8 {
                if crc & 1 != 0 {
                    crc = (crc >> 1) ^ 0xEDB8_8320;
                } else {
                    crc >>= 1;
                }
            }
        }
        !crc
    }

    #[test]
    fn sniffs_supported_image_signatures() {
        assert_eq!(
            sniff_image_content_type(b"\x89PNG\r\n\x1a\nrest"),
            Some("image/png")
        );
        assert_eq!(
            sniff_image_content_type(b"\xff\xd8\xff\xe0jpeg"),
            Some("image/jpeg")
        );
        assert_eq!(
            sniff_image_content_type(b"GIF89a\x01\x00"),
            Some("image/gif")
        );
        assert_eq!(
            sniff_image_content_type(b"RIFF\x24\x00\x00\x00WEBPVP8 "),
            Some("image/webp")
        );
        assert_eq!(sniff_image_content_type(b"<svg></svg>"), None);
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

    #[test]
    fn sanitize_avatar_strips_exif_gps_and_applies_orientation() {
        let secret = b"GPS:35.6895N,139.6917E";
        let jpeg_with_exif = build_jpeg_with_exif_orientation_and_gps(8, 4, secret);
        assert!(avatar_may_contain_metadata("image/jpeg", &jpeg_with_exif));
        assert!(jpeg_with_exif.windows(secret.len()).any(|w| w == secret));

        let sanitized = sanitize_avatar_image("image/jpeg", &jpeg_with_exif).unwrap();
        assert_eq!(sanitized.content_type, "image/jpeg");
        assert!(!avatar_may_contain_metadata(
            sanitized.content_type,
            &sanitized.data
        ));
        assert!(
            !sanitized.data.windows(secret.len()).any(|w| w == secret),
            "re-encoded JPEG must not contain secret EXIF/GPS bytes"
        );
        assert!(
            !sanitized.data.windows(4).any(|w| w == b"Exif"),
            "re-encoded JPEG must not contain Exif marker"
        );

        let decoded = ImageReader::with_format(Cursor::new(&sanitized.data), ImageFormat::Jpeg)
            .decode()
            .expect("sanitized JPEG must decode cleanly");
        // Orientation=6 rotates 8x4 into 4x8.
        assert_eq!((decoded.width(), decoded.height()), (4, 8));
    }

    #[test]
    fn sanitize_avatar_resizes_oversized_images_without_upscaling_small_ones() {
        let large_png = build_png(512, 256);
        let resized = sanitize_avatar_image("image/png", &large_png).unwrap();
        assert_eq!(resized.content_type, "image/png");
        let decoded = ImageReader::with_format(Cursor::new(&resized.data), ImageFormat::Png)
            .decode()
            .unwrap();
        assert_eq!((decoded.width(), decoded.height()), (256, 128));

        let small_png = build_png(32, 16);
        let kept = sanitize_avatar_image("image/png", &small_png).unwrap();
        let decoded_small = ImageReader::with_format(Cursor::new(&kept.data), ImageFormat::Png)
            .decode()
            .unwrap();
        assert_eq!((decoded_small.width(), decoded_small.height()), (32, 16));
    }

    #[test]
    fn sanitize_avatar_strips_png_text_metadata_chunks() {
        let base_png = build_png(16, 16);
        assert!(!avatar_may_contain_metadata("image/png", &base_png));

        let secret = b"Comment\0secret-gps-location";
        let dirty_png = inject_png_text_chunk(&base_png, b"tEXt", secret);
        assert!(avatar_may_contain_metadata("image/png", &dirty_png));

        let cleaned = sanitize_avatar_image("image/png", &dirty_png).unwrap();
        assert_eq!(cleaned.content_type, "image/png");
        assert!(!avatar_may_contain_metadata(
            cleaned.content_type,
            &cleaned.data
        ));
        assert!(!cleaned.data.windows(secret.len()).any(|w| w == secret));
    }

    #[test]
    fn sanitize_avatar_rejects_corrupt_and_oversized_dimension_images() {
        let truncated_png = b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR\x00\x00\x00\x01\x00\x00\x00\x01";
        assert!(matches!(
            sanitize_avatar_image("image/png", truncated_png),
            Err(ApiError::Validation(_))
        ));

        // Craft a PNG header claiming 10000x10000 pixels to verify decompression bomb rejection.
        let mut bomb = build_png(1, 1);
        bomb[16..20].copy_from_slice(&10_000u32.to_be_bytes());
        bomb[20..24].copy_from_slice(&10_000u32.to_be_bytes());
        let ihdr_crc = crc32_ieee(b"IHDR", &bomb[16..29]);
        bomb[29..33].copy_from_slice(&ihdr_crc.to_be_bytes());
        assert!(matches!(
            sanitize_avatar_image("image/png", &bomb),
            Err(ApiError::Validation(_))
        ));
    }

    #[tokio::test]
    async fn avatar_upload_limiter_enforces_per_user_and_global_limits() {
        let limiter = AvatarUploadLimiter::with_timeouts(
            1,
            Duration::from_millis(50),
            Duration::from_secs(5),
        );
        let user_a = Uuid::now_v7();
        let user_b = Uuid::now_v7();

        let permit_a = limiter.acquire(user_a).await.expect("first permit");

        // Same user cannot hold two concurrent uploads.
        assert!(matches!(
            limiter.acquire(user_a).await,
            Err(AvatarUploadAcquireError::UserAlreadyUploading)
        ));

        // Different user hits global capacity timeout and releases its per-user slot cleanly.
        assert!(matches!(
            limiter.acquire(user_b).await,
            Err(AvatarUploadAcquireError::CapacityExhausted)
        ));

        drop(permit_a);

        // Both user_b and user_a can now acquire sequentially.
        let permit_b = limiter
            .acquire(user_b)
            .await
            .expect("user_b slot released after capacity timeout");
        drop(permit_b);

        let _permit_a2 = limiter
            .acquire(user_a)
            .await
            .expect("user_a slot released after drop");
    }
}
