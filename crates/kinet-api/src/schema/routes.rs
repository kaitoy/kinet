//! HTTP route handlers for ticket schema inspection, admin field/option management, and schema audit logs.

use std::collections::HashSet;

use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::IntoResponse;
use axum::routing::{get, patch, post};
use axum::{Json, Router};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use sqlx::{Postgres, QueryBuilder, Transaction};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::auth::routes::is_unique_violation;
use crate::auth::{AdminUser, OperatorUser, RequesterUser};
use crate::error::{ApiError, ErrorResponse};
use crate::response::{ApiOk, ApiResponse};
use crate::schema::{
    validate_default_value, validate_field_key, validate_option_key, FieldDefinitionRecord,
    FieldKind, FieldOptionRecord, FieldScope, FieldWithOptions, TicketSchemaSnapshot,
};
use crate::tickets::search::escape_ilike_pattern;
use crate::AppState;

const MAX_LABEL_CHARS: usize = 100;
const MAX_PLACEHOLDER_CHARS: usize = 200;
const MAX_DESCRIPTION_CHARS: usize = 500;
const DEFAULT_AUDIT_LIMIT: i64 = 50;
const MAX_AUDIT_LIMIT: i64 = 100;

/// Build the router for ticket schema inspection and admin customization endpoints.
pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/v1/schema", get(get_schema))
        .route("/api/v1/portal/schema", get(get_portal_schema))
        .route("/api/v1/schema/fields", post(create_field))
        .route(
            "/api/v1/schema/fields/{id}",
            patch(update_field).delete(delete_field),
        )
        .route("/api/v1/schema/fields/reorder", post(reorder_fields))
        .route("/api/v1/schema/fields/{id}/options", post(create_option))
        .route(
            "/api/v1/schema/fields/{id}/options/reorder",
            post(reorder_options),
        )
        .route(
            "/api/v1/schema/options/{id}",
            patch(update_option).delete(delete_option),
        )
        .route("/api/v1/schema/audit-logs", get(list_schema_audit_logs))
}

/// Full or portal-scoped ticket field and option schema response.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct TicketSchemaResponse {
    pub fields: Vec<FieldWithOptions>,
}

/// Initial option specification accepted when creating a `select` or `multi_select` custom field.
#[derive(Debug, Clone, Deserialize, ToSchema)]
pub struct CreateInitialOptionInput {
    pub option_key: String,
    pub label: String,
    #[serde(default)]
    pub description: Option<String>,
}

/// Request payload for `POST /api/v1/schema/fields`.
#[derive(Debug, Clone, Deserialize, ToSchema)]
pub struct CreateFieldRequest {
    pub field_key: String,
    pub label: String,
    pub scope: String,
    pub field_kind: String,
    #[serde(default)]
    pub is_required: bool,
    #[serde(default)]
    pub default_value: Option<Value>,
    #[serde(default)]
    pub placeholder: Option<String>,
    #[serde(default)]
    pub requester_visible: bool,
    #[serde(default)]
    pub options: Vec<CreateInitialOptionInput>,
}

/// Request payload for `PATCH /api/v1/schema/fields/{id}`.
#[derive(Debug, Clone, Deserialize, ToSchema)]
pub struct UpdateFieldRequest {
    #[serde(default)]
    pub label: Option<String>,
    #[serde(default)]
    pub is_required: Option<bool>,
    #[serde(default)]
    pub default_value: Option<Value>,
    #[serde(default)]
    pub placeholder: Option<String>,
    #[serde(default)]
    pub requester_visible: Option<bool>,
    #[serde(default)]
    pub is_active: Option<bool>,
    #[serde(default)]
    pub display_order: Option<i32>,
}

/// Request payload for `POST /api/v1/schema/fields/reorder`.
#[derive(Debug, Clone, Deserialize, ToSchema)]
pub struct ReorderFieldsRequest {
    pub scope: String,
    pub field_ids: Vec<Uuid>,
}

/// Request payload for `POST /api/v1/schema/fields/{id}/options`.
#[derive(Debug, Clone, Deserialize, ToSchema)]
pub struct CreateOptionRequest {
    pub option_key: String,
    pub label: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub is_closed: bool,
    #[serde(default)]
    pub is_initial: bool,
    #[serde(default)]
    pub is_reopen_target: bool,
}

/// Request payload for `PATCH /api/v1/schema/options/{id}`.
#[derive(Debug, Clone, Deserialize, ToSchema)]
pub struct UpdateOptionRequest {
    #[serde(default)]
    pub label: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub is_active: Option<bool>,
    #[serde(default)]
    pub display_order: Option<i32>,
    #[serde(default)]
    pub is_closed: Option<bool>,
    #[serde(default)]
    pub is_initial: Option<bool>,
    #[serde(default)]
    pub is_reopen_target: Option<bool>,
}

/// Request payload for `POST /api/v1/schema/fields/{id}/options/reorder`.
#[derive(Debug, Clone, Deserialize, ToSchema)]
pub struct ReorderOptionsRequest {
    pub option_ids: Vec<Uuid>,
}

/// Query parameters for `GET /api/v1/schema/audit-logs`.
#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct SchemaAuditLogsQuery {
    /// Optional case-insensitive substring filter for `action`.
    #[serde(default)]
    pub action: Option<String>,
    /// Optional exact entity type filter (`"field_definition"` or `"field_option"`).
    #[serde(default)]
    pub entity_type: Option<String>,
    /// Optional case-insensitive substring filter for actor display name.
    #[serde(default)]
    pub actor: Option<String>,
    /// Optional sort column (`"action"`, `"entity_type"`, `"actor"`, or `"created_at"`).
    #[serde(default)]
    pub sort_by: Option<String>,
    /// Optional sort direction (`"asc"` or `"desc"`).
    #[serde(default)]
    pub sort_dir: Option<String>,
    /// Maximum number of records to return (`1..=100`, defaults to `50`).
    #[serde(default)]
    pub limit: Option<i64>,
    /// Number of matching records to skip (`>= 0`, defaults to `0`).
    #[serde(default)]
    pub offset: Option<i64>,
}

/// Schema audit log entry enriched with actor display name.
#[derive(Debug, Clone, Serialize, sqlx::FromRow, ToSchema)]
pub struct SchemaAuditLogItem {
    pub id: Uuid,
    pub actor_id: Uuid,
    pub actor_display_name: String,
    pub entity_type: String,
    pub entity_id: Uuid,
    pub action: String,
    #[schema(value_type = Object)]
    pub diffs: Value,
    pub request_id: Option<String>,
    pub created_at: DateTime<Utc>,
}

/// Paginated response returned by `GET /api/v1/schema/audit-logs`.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct SchemaAuditLogsResponse {
    pub items: Vec<SchemaAuditLogItem>,
    pub total: i64,
    pub limit: i64,
    pub offset: i64,
}

/// Return all ticket field definitions and selectable options (active and inactive) for operators/admins.
#[utoipa::path(
    get,
    path = "/api/v1/schema",
    operation_id = "schema_get",
    tag = "schema",
    security(("bearer_auth" = [])),
    responses(
        (status = 200, description = "Full ticket field and option schema", body = ApiResponse<TicketSchemaResponse>),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
        (status = 403, description = "Operator or admin role required", body = ErrorResponse),
    )
)]
pub async fn get_schema(
    State(state): State<AppState>,
    OperatorUser(operator): OperatorUser,
) -> Result<impl IntoResponse, ApiError> {
    let snapshot = TicketSchemaSnapshot::load(&state.pool, operator.tenant_id).await?;
    Ok(ApiOk(TicketSchemaResponse {
        fields: snapshot.fields().to_vec(),
    }))
}

/// Return the requester-safe subset of ticket field definitions and options for the Requester Portal.
#[utoipa::path(
    get,
    path = "/api/v1/portal/schema",
    operation_id = "portal_get_schema",
    tag = "schema",
    security(("bearer_auth" = [])),
    responses(
        (status = 200, description = "Portal-visible ticket field and option schema", body = ApiResponse<TicketSchemaResponse>),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
        (status = 403, description = "Requester role required", body = ErrorResponse),
    )
)]
pub async fn get_portal_schema(
    State(state): State<AppState>,
    RequesterUser(requester): RequesterUser,
) -> Result<impl IntoResponse, ApiError> {
    let snapshot = TicketSchemaSnapshot::load(&state.pool, requester.tenant_id).await?;
    Ok(ApiOk(TicketSchemaResponse {
        fields: snapshot.portal_fields(),
    }))
}

/// Create a custom `tickets.details` field definition (and optional initial options for select fields).
#[utoipa::path(
    post,
    path = "/api/v1/schema/fields",
    operation_id = "schema_create_field",
    tag = "schema",
    security(("bearer_auth" = [])),
    request_body = CreateFieldRequest,
    responses(
        (status = 201, description = "Created field definition with options", body = ApiResponse<FieldWithOptions>),
        (status = 400, description = "Validation error", body = ErrorResponse),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
        (status = 403, description = "Admin role required", body = ErrorResponse),
        (status = 409, description = "Field key conflict", body = ErrorResponse),
    )
)]
pub async fn create_field(
    State(state): State<AppState>,
    AdminUser(admin): AdminUser,
    headers: HeaderMap,
    Json(req): Json<CreateFieldRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let field_key = req.field_key.trim();
    validate_field_key(field_key)?;
    let label = validate_label(&req.label)?;
    let scope = FieldScope::parse(req.scope.trim())?;
    let field_kind = FieldKind::parse(req.field_kind.trim())?;
    let placeholder = normalize_optional_limited(
        req.placeholder.as_deref(),
        MAX_PLACEHOLDER_CHARS,
        "placeholder",
    )?;

    if !field_kind.has_options() && !req.options.is_empty() {
        return Err(ApiError::Validation(format!(
            "field kind '{}' does not accept selectable options",
            field_kind.as_str()
        )));
    }

    let mut validated_opts = Vec::with_capacity(req.options.len());
    let mut seen_opt_keys = HashSet::with_capacity(req.options.len());
    for opt in &req.options {
        let opt_key = opt.option_key.trim();
        validate_option_key(opt_key)?;
        if !seen_opt_keys.insert(opt_key.to_string()) {
            return Err(ApiError::Validation(format!(
                "duplicate option_key '{opt_key}' in initial options"
            )));
        }
        let opt_label = validate_label(&opt.label)?;
        let opt_desc = normalize_optional_limited(
            opt.description.as_deref(),
            MAX_DESCRIPTION_CHARS,
            "description",
        )?;
        validated_opts.push((opt_key.to_string(), opt_label, opt_desc));
    }

    let active_opt_keys: Vec<&str> = validated_opts.iter().map(|(k, _, _)| k.as_str()).collect();
    let default_value = match req.default_value {
        None | Some(Value::Null) => None,
        Some(val) => {
            validate_default_value(field_kind, &val, &active_opt_keys)?;
            Some(val)
        }
    };

    let request_id = extract_request_id(&headers);
    let mut tx = state.pool.begin().await?;

    // Check key collisions within the same scope or across global <-> per-type scopes.
    let collision_exists: bool = if scope == FieldScope::Global {
        sqlx::query_scalar(
            "SELECT EXISTS (
                 SELECT 1 FROM ticket_field_definitions
                 WHERE tenant_id = $2 AND storage_kind = 'detail' AND field_key = $1
             )",
        )
        .bind(field_key)
        .bind(admin.tenant_id)
        .fetch_one(&mut *tx)
        .await?
    } else {
        sqlx::query_scalar(
            "SELECT EXISTS (
                 SELECT 1 FROM ticket_field_definitions
                 WHERE tenant_id = $3
                   AND storage_kind = 'detail'
                   AND field_key = $1
                   AND (scope = 'global' OR scope = $2)
             )",
        )
        .bind(field_key)
        .bind(scope.as_str())
        .bind(admin.tenant_id)
        .fetch_one(&mut *tx)
        .await?
    };

    if collision_exists {
        return Err(ApiError::BusinessConflict(format!(
            "Field key '{field_key}' already exists in scope '{}' or conflicts with a global/per-type field",
            scope.as_str()
        )));
    }

    let next_order: i32 = sqlx::query_scalar(
        "SELECT COALESCE(MAX(display_order) + 1, 0)
         FROM ticket_field_definitions
         WHERE scope = $1 AND tenant_id = $2",
    )
    .bind(scope.as_str())
    .bind(admin.tenant_id)
    .fetch_one(&mut *tx)
    .await?;

    let field_id = Uuid::now_v7();
    let definition: FieldDefinitionRecord = sqlx::query_as(
        "INSERT INTO ticket_field_definitions (
             id, field_key, label, scope, field_kind, storage_kind, is_system,
             is_required, default_value, placeholder, display_order, requester_visible, is_active,
             tenant_id
         )
         VALUES ($1, $2, $3, $4, $5, 'detail', FALSE, $6, $7, $8, $9, $10, TRUE, $11)
         RETURNING id, field_key, label, scope, field_kind, storage_kind, is_system,
                   is_required, default_value, placeholder, display_order,
                   requester_visible, is_active, created_at, updated_at",
    )
    .bind(field_id)
    .bind(field_key)
    .bind(&label)
    .bind(scope.as_str())
    .bind(field_kind.as_str())
    .bind(req.is_required)
    .bind(&default_value)
    .bind(&placeholder)
    .bind(next_order)
    .bind(req.requester_visible)
    .bind(admin.tenant_id)
    .fetch_one(&mut *tx)
    .await
    .map_err(|err| {
        if is_unique_violation(&err) {
            ApiError::BusinessConflict(format!(
                "Field key '{field_key}' already exists in scope '{}'",
                scope.as_str()
            ))
        } else {
            ApiError::from(err)
        }
    })?;

    let mut created_options = Vec::with_capacity(validated_opts.len());
    for (idx, (opt_key, opt_label, opt_desc)) in validated_opts.into_iter().enumerate() {
        let opt_row: FieldOptionRecord = sqlx::query_as(
            "INSERT INTO ticket_field_options (
                 id, field_definition_id, option_key, label, description, display_order,
                 is_active, is_closed, is_initial, is_reopen_target, tenant_id
             )
             VALUES ($1, $2, $3, $4, $5, $6, TRUE, FALSE, FALSE, FALSE, $7)
             RETURNING id, field_definition_id, option_key, label, description,
                       display_order, is_active, is_closed, is_initial, is_reopen_target,
                       created_at, updated_at",
        )
        .bind(Uuid::now_v7())
        .bind(field_id)
        .bind(&opt_key)
        .bind(&opt_label)
        .bind(&opt_desc)
        .bind(idx as i32)
        .bind(admin.tenant_id)
        .fetch_one(&mut *tx)
        .await?;
        created_options.push(opt_row);
    }

    let diffs = json!({
        "field_key": { "before": null, "after": definition.field_key },
        "label": { "before": null, "after": definition.label },
        "scope": { "before": null, "after": definition.scope },
        "field_kind": { "before": null, "after": definition.field_kind },
        "is_required": { "before": null, "after": definition.is_required },
        "default_value": { "before": null, "after": definition.default_value },
        "requester_visible": { "before": null, "after": definition.requester_visible },
        "options_count": { "before": 0, "after": created_options.len() }
    });
    insert_schema_audit_log(
        &mut tx,
        admin.user_id,
        "field_definition",
        field_id,
        "field_created",
        &diffs,
        request_id.as_deref(),
    )
    .await?;

    tx.commit().await?;

    Ok((
        StatusCode::CREATED,
        ApiOk(FieldWithOptions {
            definition,
            options: created_options,
        }),
    ))
}

/// Update mutable metadata properties on an existing ticket field definition.
#[utoipa::path(
    patch,
    path = "/api/v1/schema/fields/{id}",
    operation_id = "schema_update_field",
    tag = "schema",
    security(("bearer_auth" = [])),
    params(("id" = Uuid, Path, description = "Field definition UUID")),
    request_body = UpdateFieldRequest,
    responses(
        (status = 200, description = "Updated field definition with options", body = ApiResponse<FieldWithOptions>),
        (status = 400, description = "Validation error", body = ErrorResponse),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
        (status = 403, description = "Admin role required", body = ErrorResponse),
        (status = 404, description = "Field definition not found", body = ErrorResponse),
    )
)]
pub async fn update_field(
    State(state): State<AppState>,
    AdminUser(admin): AdminUser,
    Path(field_id): Path<Uuid>,
    headers: HeaderMap,
    Json(req): Json<UpdateFieldRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let request_id = extract_request_id(&headers);
    let mut tx = state.pool.begin().await?;

    let current = lock_field_definition(&mut tx, admin.tenant_id, field_id).await?;
    let options = load_field_options(&mut tx, field_id).await?;
    let field_kind = FieldKind::parse(&current.field_kind)?;

    let next_label = match req.label.as_deref() {
        Some(raw) => validate_label(raw)?,
        None => current.label.clone(),
    };
    let next_required = req.is_required.unwrap_or(current.is_required);
    if current.is_system && !next_required {
        return Err(ApiError::Validation(format!(
            "system field '{}' must remain required",
            current.field_key
        )));
    }

    let next_active = req.is_active.unwrap_or(current.is_active);
    if current.is_system && !next_active {
        return Err(ApiError::Validation(format!(
            "system field '{}' cannot be deactivated",
            current.field_key
        )));
    }

    let next_placeholder = match req.placeholder.as_deref() {
        Some(raw) => normalize_optional_limited(Some(raw), MAX_PLACEHOLDER_CHARS, "placeholder")?,
        None => current.placeholder.clone(),
    };
    let next_requester_visible = req.requester_visible.unwrap_or(current.requester_visible);
    if current.is_system && next_requester_visible != current.requester_visible {
        return Err(ApiError::Validation(format!(
            "system field '{}' portal visibility cannot be changed",
            current.field_key
        )));
    }
    let next_order = req.display_order.unwrap_or(current.display_order);

    let active_opt_keys: Vec<&str> = options
        .iter()
        .filter(|o| o.is_active)
        .map(|o| o.option_key.as_str())
        .collect();
    let next_default_value = match req.default_value {
        None => current.default_value.clone(),
        Some(Value::Null) => None,
        Some(val) => {
            if current.storage_kind == "status" {
                return Err(ApiError::Validation(
                    "status fields use the option's is_initial flag instead of default_value"
                        .to_string(),
                ));
            }
            validate_default_value(field_kind, &val, &active_opt_keys)?;
            Some(val)
        }
    };

    let mut diffs = Map::new();
    record_diff_if_changed(&mut diffs, "label", json!(current.label), json!(next_label));
    record_diff_if_changed(
        &mut diffs,
        "is_required",
        json!(current.is_required),
        json!(next_required),
    );
    record_diff_if_changed(
        &mut diffs,
        "default_value",
        json!(current.default_value),
        json!(next_default_value),
    );
    record_diff_if_changed(
        &mut diffs,
        "placeholder",
        json!(current.placeholder),
        json!(next_placeholder),
    );
    record_diff_if_changed(
        &mut diffs,
        "requester_visible",
        json!(current.requester_visible),
        json!(next_requester_visible),
    );
    record_diff_if_changed(
        &mut diffs,
        "is_active",
        json!(current.is_active),
        json!(next_active),
    );
    record_diff_if_changed(
        &mut diffs,
        "display_order",
        json!(current.display_order),
        json!(next_order),
    );

    if diffs.is_empty() {
        tx.commit().await?;
        return Ok(ApiOk(FieldWithOptions {
            definition: current,
            options,
        }));
    }

    let updated: FieldDefinitionRecord = sqlx::query_as(
        "UPDATE ticket_field_definitions
         SET label = $2,
             is_required = $3,
             default_value = $4,
             placeholder = $5,
             requester_visible = $6,
             is_active = $7,
             display_order = $8,
             updated_at = NOW()
         WHERE id = $1
         RETURNING id, field_key, label, scope, field_kind, storage_kind, is_system,
                   is_required, default_value, placeholder, display_order,
                   requester_visible, is_active, created_at, updated_at",
    )
    .bind(field_id)
    .bind(&next_label)
    .bind(next_required)
    .bind(&next_default_value)
    .bind(&next_placeholder)
    .bind(next_requester_visible)
    .bind(next_active)
    .bind(next_order)
    .fetch_one(&mut *tx)
    .await?;

    let action = if current.is_active && !next_active {
        "field_deactivated"
    } else if !current.is_active && next_active {
        "field_reactivated"
    } else {
        "field_updated"
    };

    insert_schema_audit_log(
        &mut tx,
        admin.user_id,
        "field_definition",
        field_id,
        action,
        &Value::Object(diffs),
        request_id.as_deref(),
    )
    .await?;

    tx.commit().await?;

    Ok(ApiOk(FieldWithOptions {
        definition: updated,
        options,
    }))
}

/// Reorder all field definitions belonging to a single scope.
#[utoipa::path(
    post,
    path = "/api/v1/schema/fields/reorder",
    operation_id = "schema_reorder_fields",
    tag = "schema",
    security(("bearer_auth" = [])),
    request_body = ReorderFieldsRequest,
    responses(
        (status = 200, description = "Updated schema after reordering fields", body = ApiResponse<TicketSchemaResponse>),
        (status = 400, description = "Validation error", body = ErrorResponse),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
        (status = 403, description = "Admin role required", body = ErrorResponse),
    )
)]
pub async fn reorder_fields(
    State(state): State<AppState>,
    AdminUser(admin): AdminUser,
    headers: HeaderMap,
    Json(req): Json<ReorderFieldsRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let scope = FieldScope::parse(req.scope.trim())?;
    let request_id = extract_request_id(&headers);
    let mut tx = state.pool.begin().await?;

    let existing_ids: Vec<Uuid> = sqlx::query_scalar(
        "SELECT id FROM ticket_field_definitions
         WHERE scope = $1 AND tenant_id = $2
         ORDER BY display_order ASC, id ASC
         FOR UPDATE",
    )
    .bind(scope.as_str())
    .bind(admin.tenant_id)
    .fetch_all(&mut *tx)
    .await?;

    validate_exact_reorder_ids(&existing_ids, &req.field_ids, "field_ids")?;

    for (idx, id) in req.field_ids.iter().enumerate() {
        sqlx::query(
            "UPDATE ticket_field_definitions
             SET display_order = $2, updated_at = NOW()
             WHERE id = $1",
        )
        .bind(id)
        .bind(idx as i32)
        .execute(&mut *tx)
        .await?;
    }

    if let Some(&first_id) = req.field_ids.first() {
        let diffs = json!({
            "scope": scope.as_str(),
            "order": { "before": existing_ids, "after": req.field_ids }
        });
        insert_schema_audit_log(
            &mut tx,
            admin.user_id,
            "field_definition",
            first_id,
            "field_reordered",
            &diffs,
            request_id.as_deref(),
        )
        .await?;
    }

    let snapshot = TicketSchemaSnapshot::load_tx(&mut tx, admin.tenant_id).await?;
    tx.commit().await?;

    Ok(ApiOk(TicketSchemaResponse {
        fields: snapshot.fields().to_vec(),
    }))
}

/// Permanently delete an unused non-system custom field definition.
#[utoipa::path(
    delete,
    path = "/api/v1/schema/fields/{id}",
    operation_id = "schema_delete_field",
    tag = "schema",
    security(("bearer_auth" = [])),
    params(("id" = Uuid, Path, description = "Field definition UUID")),
    responses(
        (status = 204, description = "Field deleted"),
        (status = 400, description = "System field cannot be deleted", body = ErrorResponse),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
        (status = 403, description = "Admin role required", body = ErrorResponse),
        (status = 404, description = "Field definition not found", body = ErrorResponse),
        (status = 409, description = "Field is referenced by existing or archived tickets", body = ErrorResponse),
    )
)]
pub async fn delete_field(
    State(state): State<AppState>,
    AdminUser(admin): AdminUser,
    Path(field_id): Path<Uuid>,
    headers: HeaderMap,
) -> Result<impl IntoResponse, ApiError> {
    let request_id = extract_request_id(&headers);
    let mut tx = state.pool.begin().await?;

    let current = lock_field_definition(&mut tx, admin.tenant_id, field_id).await?;
    if current.is_system {
        return Err(ApiError::Validation(format!(
            "system field '{}' cannot be deleted",
            current.field_key
        )));
    }

    let in_use: bool = sqlx::query_scalar(
        "SELECT EXISTS (
             SELECT 1 FROM tickets
             WHERE tenant_id = $3
               AND details ? $1
               AND ($2 = 'global' OR ticket_type = $2)
         )",
    )
    .bind(&current.field_key)
    .bind(&current.scope)
    .bind(admin.tenant_id)
    .fetch_one(&mut *tx)
    .await?;

    if in_use {
        return Err(ApiError::BusinessConflict(format!(
            "Field '{}' is used by existing tickets and cannot be deleted; deactivate it instead.",
            current.field_key
        )));
    }

    sqlx::query("DELETE FROM ticket_field_definitions WHERE id = $1")
        .bind(field_id)
        .execute(&mut *tx)
        .await?;

    let diffs = json!({
        "field_key": { "before": current.field_key, "after": null },
        "scope": { "before": current.scope, "after": null },
        "label": { "before": current.label, "after": null }
    });
    insert_schema_audit_log(
        &mut tx,
        admin.user_id,
        "field_definition",
        field_id,
        "field_deleted",
        &diffs,
        request_id.as_deref(),
    )
    .await?;

    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Add a selectable option to a `select` or `multi_select` field (`status`, `priority`, or detail).
#[utoipa::path(
    post,
    path = "/api/v1/schema/fields/{id}/options",
    operation_id = "schema_create_option",
    tag = "schema",
    security(("bearer_auth" = [])),
    params(("id" = Uuid, Path, description = "Parent field definition UUID")),
    request_body = CreateOptionRequest,
    responses(
        (status = 201, description = "Created option record", body = ApiResponse<FieldOptionRecord>),
        (status = 400, description = "Validation error", body = ErrorResponse),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
        (status = 403, description = "Admin role required", body = ErrorResponse),
        (status = 404, description = "Parent field definition not found", body = ErrorResponse),
        (status = 409, description = "Option key already exists on this field", body = ErrorResponse),
    )
)]
pub async fn create_option(
    State(state): State<AppState>,
    AdminUser(admin): AdminUser,
    Path(field_id): Path<Uuid>,
    headers: HeaderMap,
    Json(req): Json<CreateOptionRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let option_key = req.option_key.trim();
    validate_option_key(option_key)?;
    let label = validate_label(&req.label)?;
    let description = normalize_optional_limited(
        req.description.as_deref(),
        MAX_DESCRIPTION_CHARS,
        "description",
    )?;
    let request_id = extract_request_id(&headers);

    let mut tx = state.pool.begin().await?;
    let parent = lock_field_definition(&mut tx, admin.tenant_id, field_id).await?;
    let kind = FieldKind::parse(&parent.field_kind)?;
    if !kind.has_options() {
        return Err(ApiError::Validation(format!(
            "field '{}' of kind '{}' does not support selectable options",
            parent.field_key, parent.field_kind
        )));
    }

    let is_status = parent.storage_kind == "status";
    if !is_status && (req.is_closed || req.is_initial || req.is_reopen_target) {
        return Err(ApiError::Validation(
            "is_closed, is_initial, and is_reopen_target are only valid for status fields"
                .to_string(),
        ));
    }
    if req.is_closed && (req.is_initial || req.is_reopen_target) {
        return Err(ApiError::Validation(
            "a closed status cannot be marked as initial or reopen target".to_string(),
        ));
    }

    if is_status {
        if req.is_initial {
            sqlx::query(
                "UPDATE ticket_field_options
                 SET is_initial = FALSE, updated_at = NOW()
                 WHERE field_definition_id = $1 AND is_initial = TRUE",
            )
            .bind(field_id)
            .execute(&mut *tx)
            .await?;
        }
        if req.is_reopen_target {
            sqlx::query(
                "UPDATE ticket_field_options
                 SET is_reopen_target = FALSE, updated_at = NOW()
                 WHERE field_definition_id = $1 AND is_reopen_target = TRUE",
            )
            .bind(field_id)
            .execute(&mut *tx)
            .await?;
        }
    }

    let next_order: i32 = sqlx::query_scalar(
        "SELECT COALESCE(MAX(display_order) + 1, 0)
         FROM ticket_field_options
         WHERE field_definition_id = $1",
    )
    .bind(field_id)
    .fetch_one(&mut *tx)
    .await?;

    let opt_id = Uuid::now_v7();
    let created: FieldOptionRecord = sqlx::query_as(
        "INSERT INTO ticket_field_options (
             id, field_definition_id, option_key, label, description, display_order,
             is_active, is_closed, is_initial, is_reopen_target, tenant_id
         )
         VALUES ($1, $2, $3, $4, $5, $6, TRUE, $7, $8, $9, $10)
         RETURNING id, field_definition_id, option_key, label, description,
                   display_order, is_active, is_closed, is_initial, is_reopen_target,
                   created_at, updated_at",
    )
    .bind(opt_id)
    .bind(field_id)
    .bind(option_key)
    .bind(&label)
    .bind(&description)
    .bind(next_order)
    .bind(req.is_closed)
    .bind(req.is_initial)
    .bind(req.is_reopen_target)
    .bind(admin.tenant_id)
    .fetch_one(&mut *tx)
    .await
    .map_err(|err| {
        if is_unique_violation(&err) {
            ApiError::BusinessConflict(format!(
                "Option key '{option_key}' already exists on field '{}'",
                parent.field_key
            ))
        } else {
            ApiError::from(err)
        }
    })?;

    let diffs = json!({
        "field_id": field_id,
        "field_key": parent.field_key,
        "scope": parent.scope,
        "option_key": { "before": null, "after": created.option_key },
        "label": { "before": null, "after": created.label },
        "is_closed": { "before": null, "after": created.is_closed },
        "is_initial": { "before": null, "after": created.is_initial },
        "is_reopen_target": { "before": null, "after": created.is_reopen_target }
    });
    insert_schema_audit_log(
        &mut tx,
        admin.user_id,
        "field_option",
        opt_id,
        "option_created",
        &diffs,
        request_id.as_deref(),
    )
    .await?;

    tx.commit().await?;

    Ok((StatusCode::CREATED, ApiOk(created)))
}

/// Update an existing selectable option (label, description, active state, order, and status flags).
#[utoipa::path(
    patch,
    path = "/api/v1/schema/options/{id}",
    operation_id = "schema_update_option",
    tag = "schema",
    security(("bearer_auth" = [])),
    params(("id" = Uuid, Path, description = "Option UUID")),
    request_body = UpdateOptionRequest,
    responses(
        (status = 200, description = "Updated option record", body = ApiResponse<FieldOptionRecord>),
        (status = 400, description = "Validation or workflow invariant error", body = ErrorResponse),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
        (status = 403, description = "Admin role required", body = ErrorResponse),
        (status = 404, description = "Option not found", body = ErrorResponse),
        (status = 409, description = "Cannot change is_closed while tickets use this status", body = ErrorResponse),
    )
)]
pub async fn update_option(
    State(state): State<AppState>,
    AdminUser(admin): AdminUser,
    Path(option_id): Path<Uuid>,
    headers: HeaderMap,
    Json(req): Json<UpdateOptionRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let request_id = extract_request_id(&headers);
    let mut tx = state.pool.begin().await?;

    let parent_id: Uuid = sqlx::query_scalar(
        "SELECT field_definition_id FROM ticket_field_options WHERE id = $1 AND tenant_id = $2",
    )
    .bind(option_id)
    .bind(admin.tenant_id)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or(ApiError::NotFound)?;

    let parent = lock_field_definition(&mut tx, admin.tenant_id, parent_id).await?;
    let siblings = lock_field_options(&mut tx, parent_id).await?;
    let current = siblings
        .iter()
        .find(|o| o.id == option_id)
        .ok_or(ApiError::NotFound)?
        .clone();

    let is_status = parent.storage_kind == "status";
    if !is_status
        && (req.is_closed == Some(true)
            || req.is_initial == Some(true)
            || req.is_reopen_target == Some(true))
    {
        return Err(ApiError::Validation(
            "is_closed, is_initial, and is_reopen_target are only valid for status fields"
                .to_string(),
        ));
    }

    let next_label = match req.label.as_deref() {
        Some(raw) => validate_label(raw)?,
        None => current.label.clone(),
    };
    let next_description = match req.description.as_deref() {
        Some(raw) => normalize_optional_limited(Some(raw), MAX_DESCRIPTION_CHARS, "description")?,
        None => current.description.clone(),
    };
    let next_active = req.is_active.unwrap_or(current.is_active);
    let next_order = req.display_order.unwrap_or(current.display_order);
    let next_closed = req.is_closed.unwrap_or(current.is_closed);
    let next_initial = req.is_initial.unwrap_or(current.is_initial);
    let next_reopen = req.is_reopen_target.unwrap_or(current.is_reopen_target);

    if is_status {
        if current.is_initial && req.is_initial == Some(false) {
            return Err(ApiError::Validation(
                "cannot unset is_initial directly; assign is_initial on another active open status instead"
                    .to_string(),
            ));
        }
        if current.is_reopen_target && req.is_reopen_target == Some(false) {
            return Err(ApiError::Validation(
                "cannot unset is_reopen_target directly; assign is_reopen_target on another active open status instead"
                    .to_string(),
            ));
        }
        if next_closed != current.is_closed {
            let status_in_use =
                option_in_use(&mut tx, admin.tenant_id, &parent, &current.option_key).await?;
            if status_in_use {
                return Err(ApiError::BusinessConflict(format!(
                    "Status '{}' is used by existing or archived tickets and its open/closed state cannot be changed; create a new status and deactivate this one instead.",
                    current.option_key
                )));
            }
        }
        if next_closed && (next_initial || next_reopen) {
            return Err(ApiError::Validation(
                "a closed status cannot be marked as initial or reopen target".to_string(),
            ));
        }
        if !next_active && (next_initial || next_reopen) {
            return Err(ApiError::Validation(
                "cannot deactivate the current initial or reopen target status; assign another status first"
                    .to_string(),
            ));
        }

        // Verify simulated post-update state keeps >=1 active open, >=1 active closed, 1 initial, 1 reopen.
        let mut active_open = 0usize;
        let mut active_closed = 0usize;
        let mut active_initial = 0usize;
        let mut active_reopen = 0usize;
        for opt in &siblings {
            let (a, c, init, rep) = if opt.id == option_id {
                (next_active, next_closed, next_initial, next_reopen)
            } else {
                (
                    opt.is_active,
                    opt.is_closed,
                    if next_initial && !current.is_initial {
                        false
                    } else {
                        opt.is_initial
                    },
                    if next_reopen && !current.is_reopen_target {
                        false
                    } else {
                        opt.is_reopen_target
                    },
                )
            };
            if a {
                if c {
                    active_closed += 1;
                } else {
                    active_open += 1;
                }
                if init {
                    active_initial += 1;
                }
                if rep {
                    active_reopen += 1;
                }
            }
        }
        if active_open == 0 || active_closed == 0 || active_initial != 1 || active_reopen != 1 {
            return Err(ApiError::Validation(
                "each ticket type must retain at least one active open status, one active closed status, one initial status, and one reopen target status"
                    .to_string(),
            ));
        }

        // Atomically transfer single-owner flags before updating this row.
        if next_initial && !current.is_initial {
            sqlx::query(
                "UPDATE ticket_field_options
                 SET is_initial = FALSE, updated_at = NOW()
                 WHERE field_definition_id = $1 AND is_initial = TRUE AND id <> $2",
            )
            .bind(parent_id)
            .bind(option_id)
            .execute(&mut *tx)
            .await?;
        }
        if next_reopen && !current.is_reopen_target {
            sqlx::query(
                "UPDATE ticket_field_options
                 SET is_reopen_target = FALSE, updated_at = NOW()
                 WHERE field_definition_id = $1 AND is_reopen_target = TRUE AND id <> $2",
            )
            .bind(parent_id)
            .bind(option_id)
            .execute(&mut *tx)
            .await?;
        }
    } else if parent.storage_kind == "priority" {
        let remaining_active = siblings
            .iter()
            .filter(|o| {
                if o.id == option_id {
                    next_active
                } else {
                    o.is_active
                }
            })
            .count();
        if remaining_active == 0 {
            return Err(ApiError::Validation(
                "priority must retain at least one active option".to_string(),
            ));
        }
    }

    let mut diffs = Map::new();
    record_diff_if_changed(&mut diffs, "label", json!(current.label), json!(next_label));
    record_diff_if_changed(
        &mut diffs,
        "description",
        json!(current.description),
        json!(next_description),
    );
    record_diff_if_changed(
        &mut diffs,
        "is_active",
        json!(current.is_active),
        json!(next_active),
    );
    record_diff_if_changed(
        &mut diffs,
        "display_order",
        json!(current.display_order),
        json!(next_order),
    );
    record_diff_if_changed(
        &mut diffs,
        "is_closed",
        json!(current.is_closed),
        json!(next_closed),
    );
    record_diff_if_changed(
        &mut diffs,
        "is_initial",
        json!(current.is_initial),
        json!(next_initial),
    );
    record_diff_if_changed(
        &mut diffs,
        "is_reopen_target",
        json!(current.is_reopen_target),
        json!(next_reopen),
    );

    if diffs.is_empty() {
        tx.commit().await?;
        return Ok(ApiOk(current));
    }

    let updated: FieldOptionRecord = sqlx::query_as(
        "UPDATE ticket_field_options
         SET label = $2,
             description = $3,
             is_active = $4,
             display_order = $5,
             is_closed = $6,
             is_initial = $7,
             is_reopen_target = $8,
             updated_at = NOW()
         WHERE id = $1
         RETURNING id, field_definition_id, option_key, label, description,
                   display_order, is_active, is_closed, is_initial, is_reopen_target,
                   created_at, updated_at",
    )
    .bind(option_id)
    .bind(&next_label)
    .bind(&next_description)
    .bind(next_active)
    .bind(next_order)
    .bind(next_closed)
    .bind(next_initial)
    .bind(next_reopen)
    .fetch_one(&mut *tx)
    .await?;

    if current.is_active && !next_active {
        let remaining_active_keys: Vec<String> = siblings
            .iter()
            .filter(|o| o.id != option_id && o.is_active)
            .map(|o| o.option_key.clone())
            .collect();
        reconcile_default_value_after_option_removal(
            &mut tx,
            &parent,
            &current.option_key,
            &remaining_active_keys,
            &mut diffs,
        )
        .await?;
    }

    let action = if current.is_active && !next_active {
        "option_deactivated"
    } else if !current.is_active && next_active {
        "option_reactivated"
    } else {
        "option_updated"
    };

    insert_schema_audit_log(
        &mut tx,
        admin.user_id,
        "field_option",
        option_id,
        action,
        &Value::Object(diffs),
        request_id.as_deref(),
    )
    .await?;

    tx.commit().await?;
    Ok(ApiOk(updated))
}

/// Reorder all options belonging to a single `select` or `multi_select` field.
#[utoipa::path(
    post,
    path = "/api/v1/schema/fields/{id}/options/reorder",
    operation_id = "schema_reorder_options",
    tag = "schema",
    security(("bearer_auth" = [])),
    params(("id" = Uuid, Path, description = "Parent field definition UUID")),
    request_body = ReorderOptionsRequest,
    responses(
        (status = 200, description = "Updated field with reordered options", body = ApiResponse<FieldWithOptions>),
        (status = 400, description = "Validation error", body = ErrorResponse),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
        (status = 403, description = "Admin role required", body = ErrorResponse),
        (status = 404, description = "Parent field definition not found", body = ErrorResponse),
    )
)]
pub async fn reorder_options(
    State(state): State<AppState>,
    AdminUser(admin): AdminUser,
    Path(field_id): Path<Uuid>,
    headers: HeaderMap,
    Json(req): Json<ReorderOptionsRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let request_id = extract_request_id(&headers);
    let mut tx = state.pool.begin().await?;

    let parent = lock_field_definition(&mut tx, admin.tenant_id, field_id).await?;
    let existing = lock_field_options(&mut tx, field_id).await?;
    let existing_ids: Vec<Uuid> = existing.iter().map(|o| o.id).collect();
    validate_exact_reorder_ids(&existing_ids, &req.option_ids, "option_ids")?;

    for (idx, id) in req.option_ids.iter().enumerate() {
        sqlx::query(
            "UPDATE ticket_field_options
             SET display_order = $2, updated_at = NOW()
             WHERE id = $1",
        )
        .bind(id)
        .bind(idx as i32)
        .execute(&mut *tx)
        .await?;
    }

    if let Some(&first_id) = req.option_ids.first() {
        let diffs = json!({
            "field_id": field_id,
            "field_key": parent.field_key,
            "order": { "before": existing_ids, "after": req.option_ids }
        });
        insert_schema_audit_log(
            &mut tx,
            admin.user_id,
            "field_option",
            first_id,
            "option_reordered",
            &diffs,
            request_id.as_deref(),
        )
        .await?;
    }

    let updated_options = load_field_options(&mut tx, field_id).await?;
    tx.commit().await?;

    Ok(ApiOk(FieldWithOptions {
        definition: parent,
        options: updated_options,
    }))
}

/// Permanently delete an unused selectable option while preserving workflow invariants.
#[utoipa::path(
    delete,
    path = "/api/v1/schema/options/{id}",
    operation_id = "schema_delete_option",
    tag = "schema",
    security(("bearer_auth" = [])),
    params(("id" = Uuid, Path, description = "Option UUID")),
    responses(
        (status = 204, description = "Option deleted"),
        (status = 400, description = "Workflow invariant violation", body = ErrorResponse),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
        (status = 403, description = "Admin role required", body = ErrorResponse),
        (status = 404, description = "Option not found", body = ErrorResponse),
        (status = 409, description = "Option is referenced by existing or archived tickets", body = ErrorResponse),
    )
)]
pub async fn delete_option(
    State(state): State<AppState>,
    AdminUser(admin): AdminUser,
    Path(option_id): Path<Uuid>,
    headers: HeaderMap,
) -> Result<impl IntoResponse, ApiError> {
    let request_id = extract_request_id(&headers);
    let mut tx = state.pool.begin().await?;

    let parent_id: Uuid = sqlx::query_scalar(
        "SELECT field_definition_id FROM ticket_field_options WHERE id = $1 AND tenant_id = $2",
    )
    .bind(option_id)
    .bind(admin.tenant_id)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or(ApiError::NotFound)?;

    let parent = lock_field_definition(&mut tx, admin.tenant_id, parent_id).await?;
    let siblings = lock_field_options(&mut tx, parent_id).await?;
    let current = siblings
        .iter()
        .find(|o| o.id == option_id)
        .ok_or(ApiError::NotFound)?
        .clone();

    // Enforce workflow invariants before checking usage
    if parent.storage_kind == "status" {
        if current.is_initial || current.is_reopen_target {
            return Err(ApiError::Validation(
                "cannot delete the current initial or reopen target status; assign another status first"
                    .to_string(),
            ));
        }
        let active_open = siblings
            .iter()
            .filter(|o| o.id != option_id && o.is_active && !o.is_closed)
            .count();
        let active_closed = siblings
            .iter()
            .filter(|o| o.id != option_id && o.is_active && o.is_closed)
            .count();
        if active_open == 0 || active_closed == 0 {
            return Err(ApiError::Validation(
                "each ticket type must retain at least one active open status and one active closed status"
                    .to_string(),
            ));
        }
    } else if parent.storage_kind == "priority" {
        let active_remaining = siblings
            .iter()
            .filter(|o| o.id != option_id && o.is_active)
            .count();
        if active_remaining == 0 {
            return Err(ApiError::Validation(
                "priority must retain at least one active option".to_string(),
            ));
        }
    }

    if option_in_use(&mut tx, admin.tenant_id, &parent, &current.option_key).await? {
        return Err(ApiError::BusinessConflict(format!(
            "Option '{}' is used by existing tickets and cannot be deleted; deactivate it instead.",
            current.option_key
        )));
    }

    let mut diffs = Map::new();
    diffs.insert("field_id".to_string(), json!(parent_id));
    diffs.insert("field_key".to_string(), json!(parent.field_key));
    diffs.insert(
        "option_key".to_string(),
        json!({ "before": current.option_key, "after": null }),
    );
    diffs.insert(
        "label".to_string(),
        json!({ "before": current.label, "after": null }),
    );

    let remaining_active_keys: Vec<String> = siblings
        .iter()
        .filter(|o| o.id != option_id && o.is_active)
        .map(|o| o.option_key.clone())
        .collect();
    reconcile_default_value_after_option_removal(
        &mut tx,
        &parent,
        &current.option_key,
        &remaining_active_keys,
        &mut diffs,
    )
    .await?;

    sqlx::query("DELETE FROM ticket_field_options WHERE id = $1")
        .bind(option_id)
        .execute(&mut *tx)
        .await?;

    insert_schema_audit_log(
        &mut tx,
        admin.user_id,
        "field_option",
        option_id,
        "option_deleted",
        &Value::Object(diffs),
        request_id.as_deref(),
    )
    .await?;

    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SchemaAuditSortBy {
    Action,
    EntityType,
    Actor,
    CreatedAt,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SchemaAuditSortDir {
    Asc,
    Desc,
}

impl SchemaAuditSortDir {
    fn parse(raw: &str) -> Result<Self, ApiError> {
        match raw.to_ascii_lowercase().as_str() {
            "asc" => Ok(Self::Asc),
            "desc" => Ok(Self::Desc),
            _ => Err(ApiError::Validation(format!(
                "invalid sort_dir '{raw}'; expected 'asc' or 'desc'"
            ))),
        }
    }

    const fn as_sql(&self) -> &'static str {
        match self {
            Self::Asc => "ASC",
            Self::Desc => "DESC",
        }
    }
}

struct ParsedSchemaAuditFilters {
    action_pattern: Option<String>,
    entity_type: Option<String>,
    actor_pattern: Option<String>,
    sort_by: SchemaAuditSortBy,
    sort_dir: SchemaAuditSortDir,
    limit: i64,
    offset: i64,
}

fn parse_schema_audit_filters(
    query: &SchemaAuditLogsQuery,
) -> Result<ParsedSchemaAuditFilters, ApiError> {
    let action_pattern = query
        .action
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(escape_ilike_pattern);
    let entity_type = query
        .entity_type
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|raw| match raw {
            "field_definition" | "field_option" => Ok(raw.to_string()),
            other => Err(ApiError::Validation(format!(
                "invalid entity_type '{other}'; expected 'field_definition' or 'field_option'"
            ))),
        })
        .transpose()?;
    let actor_pattern = query
        .actor
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(escape_ilike_pattern);
    let parsed_sort_by = query
        .sort_by
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|raw| match raw {
            "action" => Ok(SchemaAuditSortBy::Action),
            "entity_type" => Ok(SchemaAuditSortBy::EntityType),
            "actor" => Ok(SchemaAuditSortBy::Actor),
            "created_at" => Ok(SchemaAuditSortBy::CreatedAt),
            other => Err(ApiError::Validation(format!(
                "invalid sort_by column '{other}'"
            ))),
        })
        .transpose()?;
    let parsed_sort_dir = query
        .sort_dir
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(SchemaAuditSortDir::parse)
        .transpose()?;
    let (sort_by, sort_dir) = match parsed_sort_by {
        Some(col) => (col, parsed_sort_dir.unwrap_or(SchemaAuditSortDir::Asc)),
        None => (
            SchemaAuditSortBy::CreatedAt,
            parsed_sort_dir.unwrap_or(SchemaAuditSortDir::Desc),
        ),
    };
    let limit = query
        .limit
        .unwrap_or(DEFAULT_AUDIT_LIMIT)
        .clamp(1, MAX_AUDIT_LIMIT);
    let offset = query.offset.unwrap_or(0).max(0);

    Ok(ParsedSchemaAuditFilters {
        action_pattern,
        entity_type,
        actor_pattern,
        sort_by,
        sort_dir,
        limit,
        offset,
    })
}

fn apply_schema_audit_filters<'a>(
    qb: &mut QueryBuilder<'a, Postgres>,
    tenant_id: Uuid,
    filters: &'a ParsedSchemaAuditFilters,
) {
    qb.push(" WHERE a.tenant_id = ");
    qb.push_bind(tenant_id);
    if let Some(ref pattern) = filters.action_pattern {
        qb.push(" AND a.action ILIKE ");
        qb.push_bind(pattern.as_str());
        qb.push(r" ESCAPE '\'");
    }
    if let Some(ref entity_type) = filters.entity_type {
        qb.push(" AND a.entity_type = ");
        qb.push_bind(entity_type.as_str());
    }
    if let Some(ref pattern) = filters.actor_pattern {
        qb.push(" AND u.display_name ILIKE ");
        qb.push_bind(pattern.as_str());
        qb.push(r" ESCAPE '\'");
    }
}

/// List paginated schema customization audit logs with optional column filters and sorting (admin-only).
#[utoipa::path(
    get,
    path = "/api/v1/schema/audit-logs",
    operation_id = "schema_list_audit_logs",
    tag = "schema",
    security(("bearer_auth" = [])),
    params(SchemaAuditLogsQuery),
    responses(
        (status = 200, description = "Paginated schema audit logs", body = ApiResponse<SchemaAuditLogsResponse>),
        (status = 400, description = "Invalid filter or sort parameter", body = ErrorResponse),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
        (status = 403, description = "Admin role required", body = ErrorResponse),
    )
)]
pub async fn list_schema_audit_logs(
    State(state): State<AppState>,
    AdminUser(admin): AdminUser,
    Query(query): Query<SchemaAuditLogsQuery>,
) -> Result<impl IntoResponse, ApiError> {
    let filters = parse_schema_audit_filters(&query)?;

    let mut count_qb = QueryBuilder::<Postgres>::new(
        "SELECT COUNT(*) FROM schema_audit_logs a JOIN users u ON u.id = a.actor_id",
    );
    apply_schema_audit_filters(&mut count_qb, admin.tenant_id, &filters);
    let total: i64 = count_qb.build_query_scalar().fetch_one(&state.pool).await?;

    let mut select_qb = QueryBuilder::<Postgres>::new(
        "SELECT
             a.id,
             a.actor_id,
             u.display_name AS actor_display_name,
             a.entity_type,
             a.entity_id,
             a.action,
             a.diffs,
             a.request_id,
             a.created_at
         FROM schema_audit_logs a
         JOIN users u ON u.id = a.actor_id",
    );
    apply_schema_audit_filters(&mut select_qb, admin.tenant_id, &filters);

    let dir = filters.sort_dir.as_sql();
    select_qb.push(" ORDER BY ");
    match filters.sort_by {
        SchemaAuditSortBy::Action => {
            select_qb.push("LOWER(a.action) ");
            select_qb.push(dir);
        }
        SchemaAuditSortBy::EntityType => {
            select_qb.push("a.entity_type ");
            select_qb.push(dir);
        }
        SchemaAuditSortBy::Actor => {
            select_qb.push("LOWER(u.display_name) ");
            select_qb.push(dir);
        }
        SchemaAuditSortBy::CreatedAt => {
            select_qb.push("a.created_at ");
            select_qb.push(dir);
        }
    }
    select_qb.push(", a.id ");
    select_qb.push(dir);
    select_qb.push(" LIMIT ");
    select_qb.push_bind(filters.limit);
    select_qb.push(" OFFSET ");
    select_qb.push_bind(filters.offset);

    let items: Vec<SchemaAuditLogItem> = select_qb.build_query_as().fetch_all(&state.pool).await?;

    Ok(ApiOk(SchemaAuditLogsResponse {
        items,
        total,
        limit: filters.limit,
        offset: filters.offset,
    }))
}

async fn lock_field_definition(
    tx: &mut Transaction<'_, Postgres>,
    tenant_id: Uuid,
    field_id: Uuid,
) -> Result<FieldDefinitionRecord, ApiError> {
    sqlx::query_as(
        "SELECT id, field_key, label, scope, field_kind, storage_kind, is_system,
                is_required, default_value, placeholder, display_order,
                requester_visible, is_active, created_at, updated_at
         FROM ticket_field_definitions
         WHERE id = $1 AND tenant_id = $2
         FOR UPDATE",
    )
    .bind(field_id)
    .bind(tenant_id)
    .fetch_optional(&mut **tx)
    .await?
    .ok_or(ApiError::NotFound)
}

async fn load_field_options(
    tx: &mut Transaction<'_, Postgres>,
    field_id: Uuid,
) -> Result<Vec<FieldOptionRecord>, ApiError> {
    let rows = sqlx::query_as(
        "SELECT id, field_definition_id, option_key, label, description,
                display_order, is_active, is_closed, is_initial, is_reopen_target,
                created_at, updated_at
         FROM ticket_field_options
         WHERE field_definition_id = $1
         ORDER BY display_order ASC, id ASC",
    )
    .bind(field_id)
    .fetch_all(&mut **tx)
    .await?;
    Ok(rows)
}

async fn lock_field_options(
    tx: &mut Transaction<'_, Postgres>,
    field_id: Uuid,
) -> Result<Vec<FieldOptionRecord>, ApiError> {
    let rows = sqlx::query_as(
        "SELECT id, field_definition_id, option_key, label, description,
                display_order, is_active, is_closed, is_initial, is_reopen_target,
                created_at, updated_at
         FROM ticket_field_options
         WHERE field_definition_id = $1
         ORDER BY display_order ASC, id ASC
         FOR UPDATE",
    )
    .bind(field_id)
    .fetch_all(&mut **tx)
    .await?;
    Ok(rows)
}

async fn option_in_use(
    tx: &mut Transaction<'_, Postgres>,
    tenant_id: Uuid,
    parent: &FieldDefinitionRecord,
    option_key: &str,
) -> Result<bool, ApiError> {
    let used: bool = match parent.storage_kind.as_str() {
        "status" => {
            sqlx::query_scalar(
                "SELECT EXISTS (
                     SELECT 1 FROM tickets
                     WHERE tenant_id = $3 AND ticket_type = $1 AND status = $2
                 )",
            )
            .bind(&parent.scope)
            .bind(option_key)
            .bind(tenant_id)
            .fetch_one(&mut **tx)
            .await?
        }
        "priority" => {
            sqlx::query_scalar(
                "SELECT EXISTS (
                     SELECT 1 FROM tickets
                     WHERE tenant_id = $2 AND priority = $1
                 )",
            )
            .bind(option_key)
            .bind(tenant_id)
            .fetch_one(&mut **tx)
            .await?
        }
        "detail" if parent.field_kind == "multi_select" => {
            sqlx::query_scalar(
                "SELECT EXISTS (
                     SELECT 1 FROM tickets
                     WHERE tenant_id = $4
                       AND ($1 = 'global' OR ticket_type = $1)
                       AND jsonb_typeof(details -> $2) = 'array'
                       AND (details -> $2) ? $3
                 )",
            )
            .bind(&parent.scope)
            .bind(&parent.field_key)
            .bind(option_key)
            .bind(tenant_id)
            .fetch_one(&mut **tx)
            .await?
        }
        _ => {
            sqlx::query_scalar(
                "SELECT EXISTS (
                     SELECT 1 FROM tickets
                     WHERE tenant_id = $4
                       AND ($1 = 'global' OR ticket_type = $1)
                       AND details ->> $2 = $3
                 )",
            )
            .bind(&parent.scope)
            .bind(&parent.field_key)
            .bind(option_key)
            .bind(tenant_id)
            .fetch_one(&mut **tx)
            .await?
        }
    };
    Ok(used)
}

async fn reconcile_default_value_after_option_removal(
    tx: &mut Transaction<'_, Postgres>,
    parent: &FieldDefinitionRecord,
    removed_key: &str,
    remaining_active_keys: &[String],
    diffs: &mut Map<String, Value>,
) -> Result<(), ApiError> {
    let Some(ref current_default) = parent.default_value else {
        return Ok(());
    };

    let next_default: Option<Option<Value>> = match parent.field_kind.as_str() {
        "select" if current_default.as_str() == Some(removed_key) => {
            if parent.storage_kind == "priority" {
                let fallback = remaining_active_keys
                    .first()
                    .map(|k| Value::String(k.clone()));
                Some(fallback)
            } else {
                Some(None)
            }
        }
        "multi_select" => {
            if let Some(arr) = current_default.as_array() {
                if arr.iter().any(|v| v.as_str() == Some(removed_key)) {
                    let filtered: Vec<Value> = arr
                        .iter()
                        .filter(|v| v.as_str() != Some(removed_key))
                        .cloned()
                        .collect();
                    if filtered.is_empty() {
                        Some(None)
                    } else {
                        Some(Some(Value::Array(filtered)))
                    }
                } else {
                    None
                }
            } else {
                None
            }
        }
        _ => None,
    };

    if let Some(replacement) = next_default {
        sqlx::query(
            "UPDATE ticket_field_definitions
             SET default_value = $2, updated_at = NOW()
             WHERE id = $1",
        )
        .bind(parent.id)
        .bind(&replacement)
        .execute(&mut **tx)
        .await?;

        diffs.insert(
            "field_default_value".to_string(),
            json!({ "before": current_default, "after": replacement }),
        );
    }

    Ok(())
}

fn validate_label(raw: &str) -> Result<String, ApiError> {
    let trimmed = raw.trim();
    let count = trimmed.chars().count();
    if count == 0 || count > MAX_LABEL_CHARS {
        return Err(ApiError::Validation(format!(
            "label must be 1..={MAX_LABEL_CHARS} characters"
        )));
    }
    Ok(trimmed.to_string())
}

fn normalize_optional_limited(
    raw: Option<&str>,
    max_chars: usize,
    name: &str,
) -> Result<Option<String>, ApiError> {
    let Some(s) = raw else {
        return Ok(None);
    };
    let trimmed = s.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    if trimmed.chars().count() > max_chars {
        return Err(ApiError::Validation(format!(
            "{name} must be at most {max_chars} characters"
        )));
    }
    Ok(Some(trimmed.to_string()))
}

fn validate_exact_reorder_ids(
    existing: &[Uuid],
    requested: &[Uuid],
    param_name: &str,
) -> Result<(), ApiError> {
    let req_set: HashSet<Uuid> = requested.iter().copied().collect();
    if req_set.len() != requested.len() {
        return Err(ApiError::Validation(format!(
            "{param_name} must not contain duplicate IDs"
        )));
    }
    let existing_set: HashSet<Uuid> = existing.iter().copied().collect();
    if req_set != existing_set {
        return Err(ApiError::Validation(format!(
            "{param_name} must contain the exact set of existing IDs"
        )));
    }
    Ok(())
}

fn record_diff_if_changed(diffs: &mut Map<String, Value>, key: &str, before: Value, after: Value) {
    if before != after {
        diffs.insert(key.to_string(), json!({ "before": before, "after": after }));
    }
}

async fn insert_schema_audit_log(
    tx: &mut Transaction<'_, Postgres>,
    actor_id: Uuid,
    entity_type: &str,
    entity_id: Uuid,
    action: &str,
    diffs: &Value,
    request_id: Option<&str>,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO schema_audit_logs (
             id, actor_id, entity_type, entity_id, action, diffs, request_id, tenant_id
         )
         VALUES ($1, $2, $3, $4, $5, $6, $7, (SELECT tenant_id FROM users WHERE id = $2))",
    )
    .bind(Uuid::now_v7())
    .bind(actor_id)
    .bind(entity_type)
    .bind(entity_id)
    .bind(action)
    .bind(diffs)
    .bind(request_id)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

fn extract_request_id(headers: &HeaderMap) -> Option<String> {
    headers
        .get("x-request-id")
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
}
