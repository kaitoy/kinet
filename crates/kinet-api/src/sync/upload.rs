use std::collections::{BTreeMap, HashSet};

use axum::extract::State;
use axum::http::HeaderMap;
use axum::response::IntoResponse;
use axum::Json;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use sqlx::{Postgres, QueryBuilder, Transaction};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::approvals::{self, ApprovalEffects, TicketState};
use crate::auth::{normalize_email, OperatorUser, TenantUser};
use crate::config::Config;
use crate::domain::comment::validate_visibility_unchanged;
use crate::domain::conflict::parse_details_value;
use crate::domain::link::validate_not_self_link;
use crate::domain::{
    resolve_ticket_patch, validate_comment_body, validate_ticket_description,
    validate_ticket_title, CommentVisibility, LinkType, TicketPatch, TicketSnapshot, TicketType,
};
use crate::error::{ApiError, ErrorResponse};
use crate::notifications::emit::{
    emit_ticket_notifications, TicketNotificationChange, TicketNotificationContext,
};
use crate::response::{request_id, ApiOk, ApiResponse};
use crate::schema::TicketSchemaSnapshot;
use crate::tickets::change::ChangeContext;
use crate::AppState;

/// Batch upload payload sent by PowerSync `uploadData()`.
#[derive(Debug, Clone, Deserialize, ToSchema)]
pub struct SyncUploadRequest {
    #[serde(default)]
    pub transaction_id: Option<i64>,
    #[serde(default)]
    pub request_id: Option<String>,
    pub ops: Vec<CrudOp>,
}

/// Single CRUD operation within a PowerSync upload batch.
#[derive(Debug, Clone, Deserialize, ToSchema)]
pub struct CrudOp {
    pub op: String,
    pub table: String,
    pub id: Uuid,
    #[serde(default)]
    #[schema(value_type = Option<Object>)]
    pub data: Option<Map<String, Value>>,
    #[serde(default)]
    #[schema(value_type = Option<Object>)]
    pub previous: Option<Map<String, Value>>,
    #[serde(default, deserialize_with = "deserialize_opt_i32")]
    pub expected_version: Option<i32>,
}

/// Response returned after committing all upload operations atomically.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct SyncUploadResponse {
    pub ok: bool,
    pub ticket_keys: BTreeMap<String, String>,
}

/// Authoritative PowerSync upload endpoint for operator mutations.
#[utoipa::path(
    post,
    path = "/api/v1/sync/upload",
    operation_id = "sync_upload",
    tag = "sync",
    security(("bearer_auth" = [])),
    request_body = SyncUploadRequest,
    responses(
        (status = 200, description = "All operations committed atomically", body = ApiResponse<SyncUploadResponse>),
        (status = 400, description = "Validation error", body = ErrorResponse),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
        (status = 403, description = "Operator role required or comment ownership violation", body = ErrorResponse),
        (status = 404, description = "Referenced record not found", body = ErrorResponse),
        (status = 405, description = "Delete operation not allowed on tickets or comments", body = ErrorResponse),
        (status = 409, description = "Optimistic locking field conflict, or a status that still needs approval", body = ErrorResponse),
    )
)]
pub async fn handle_upload(
    State(state): State<AppState>,
    OperatorUser(operator): OperatorUser,
    headers: HeaderMap,
    Json(req): Json<SyncUploadRequest>,
) -> Result<impl IntoResponse, ApiError> {
    if req.ops.len() > state.config.sync_max_ops_per_batch {
        return Err(ApiError::Validation(format!(
            "sync upload batch exceeds maximum of {} operations",
            state.config.sync_max_ops_per_batch
        )));
    }

    let request_id = resolve_request_id(&headers, &req);
    let mut tx = state.pool.begin().await?;
    let ticket_keys = apply_ops(
        &mut tx,
        &state.config,
        operator,
        request_id.as_deref(),
        &req.ops,
    )
    .await?;
    tx.commit().await?;

    Ok(ApiOk(SyncUploadResponse {
        ok: true,
        ticket_keys,
    }))
}

/// Apply operations as `operator` with everything that belongs to them: validation, approval gates,
/// audit logs and notifications. Returns the keys of the created tickets by ticket ID.
///
/// Call it before taking any other row lock in `tx`, see [`crate::tickets::lock_ticket_counters`].
pub(crate) async fn apply_ops(
    tx: &mut Transaction<'_, Postgres>,
    config: &Config,
    operator: TenantUser,
    request_id: Option<&str>,
    ops: &[CrudOp],
) -> Result<BTreeMap<String, String>, ApiError> {
    let schema = TicketSchemaSnapshot::load_tx(tx, operator.tenant_id).await?;
    apply_ops_with_schema(tx, &schema, config, operator, request_id, ops).await
}

/// [`apply_ops`] for callers that have loaded the tenant's ticket schema already.
pub(crate) async fn apply_ops_with_schema(
    tx: &mut Transaction<'_, Postgres>,
    schema: &TicketSchemaSnapshot,
    config: &Config,
    operator: TenantUser,
    request_id: Option<&str>,
    ops: &[CrudOp],
) -> Result<BTreeMap<String, String>, ApiError> {
    let mut ticket_keys = BTreeMap::new();

    // Malformed ops are skipped here; `process_op` rejects them.
    let created_types: Vec<TicketType> = ops
        .iter()
        .filter(|op| op.table == "tickets" && op.op == "PUT")
        .filter_map(|op| op.data.as_ref()?.get("ticket_type")?.as_str())
        .filter_map(|raw| TicketType::parse(raw).ok())
        .collect();
    if !created_types.is_empty() {
        crate::tickets::lock_tenant_ticket_quota(tx, operator.tenant_id).await?;
    }
    crate::tickets::lock_ticket_counters(tx, operator.tenant_id, &created_types).await?;

    for op in ops {
        process_op(
            tx,
            schema,
            config,
            operator,
            request_id,
            op,
            &mut ticket_keys,
        )
        .await?;
    }
    Ok(ticket_keys)
}

fn resolve_request_id(headers: &HeaderMap, req: &SyncUploadRequest) -> Option<String> {
    request_id(headers)
        .or_else(|| {
            req.request_id
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
        })
        .map(ToString::to_string)
        .or_else(|| req.transaction_id.map(|id| format!("tx:{id}")))
}

async fn process_op(
    tx: &mut Transaction<'_, Postgres>,
    schema: &TicketSchemaSnapshot,
    config: &Config,
    operator: TenantUser,
    request_id: Option<&str>,
    op: &CrudOp,
    ticket_keys: &mut BTreeMap<String, String>,
) -> Result<(), ApiError> {
    match (op.table.as_str(), op.op.as_str()) {
        ("tickets", "PUT") => {
            put_ticket(tx, schema, config, operator, request_id, op, ticket_keys).await
        }
        ("tickets", "PATCH") => patch_ticket(tx, schema, config, operator, request_id, op).await,
        ("tickets", "DELETE") => Err(ApiError::MethodNotAllowed(
            "tickets cannot be deleted; transition to cancelled instead".to_string(),
        )),
        ("ticket_comments", "PUT") => {
            put_comment(tx, schema, config, operator, request_id, op).await
        }
        ("ticket_comments", "PATCH") => patch_comment(tx, operator, request_id, op).await,
        ("ticket_comments", "DELETE") => Err(ApiError::MethodNotAllowed(
            "ticket comments cannot be deleted".to_string(),
        )),
        ("ticket_links", "PUT") => put_link(tx, operator, request_id, op).await,
        ("ticket_links", "DELETE") => delete_link(tx, operator, request_id, op).await,
        ("ticket_links", "PATCH") => Err(ApiError::Validation(
            "PATCH is not supported on ticket_links; delete and re-create instead".to_string(),
        )),
        ("ticket_watchers", "PUT") => put_watcher(tx, operator, request_id, op).await,
        ("ticket_watchers", "DELETE") => delete_watcher(tx, operator, request_id, op).await,
        (table, verb)
            if matches!(
                table,
                "tickets" | "ticket_comments" | "ticket_links" | "ticket_watchers"
            ) =>
        {
            Err(ApiError::Validation(format!(
                "unsupported sync op '{verb}' for table '{table}'"
            )))
        }
        (table, _) => Err(ApiError::Validation(format!(
            "unknown sync table '{table}'"
        ))),
    }
}

async fn put_ticket(
    tx: &mut Transaction<'_, Postgres>,
    schema: &TicketSchemaSnapshot,
    config: &Config,
    operator: TenantUser,
    request_id: Option<&str>,
    op: &CrudOp,
    ticket_keys: &mut BTreeMap<String, String>,
) -> Result<(), ApiError> {
    if let Some(existing_key) = sqlx::query_scalar::<_, String>(
        "SELECT ticket_key FROM tickets WHERE id = $1 AND tenant_id = $2",
    )
    .bind(op.id)
    .bind(operator.tenant_id)
    .fetch_optional(&mut **tx)
    .await?
    {
        ticket_keys.insert(op.id.to_string(), existing_key);
        return Ok(());
    }

    let data = require_data(op)?;
    let ticket_type = TicketType::parse(require_str(data, "ticket_type")?)?;
    let title = require_non_empty_trimmed_str(data, "title")?;
    validate_ticket_title(&title)?;
    let description = optional_str_default(data, "description", "")?;
    validate_ticket_description(&description)?;
    let default_status = schema.default_initial_status(ticket_type)?;
    let status = optional_str_default(data, "status", default_status)?;
    schema.validate_status(ticket_type, &status, None)?;

    let default_priority = schema.default_priority()?;
    let priority = optional_str_default(data, "priority", default_priority)?;
    schema.validate_priority(&priority, None)?;

    let raw_details = match data.get("details") {
        None | Some(Value::Null) => Map::new(),
        Some(val) => parse_details_value(val).ok_or_else(|| {
            ApiError::Validation(
                "details must be a JSON object or JSON-encoded object string".to_string(),
            )
        })?,
    };
    let details =
        schema.normalize_and_validate_details_for_create(ticket_type, &raw_details, false)?;

    let ctx = ChangeContext {
        schema,
        config,
        tenant_id: operator.tenant_id,
        actor_id: operator.user_id,
        request_id,
    };
    if let Some(reason) =
        approvals::gate_error(tx, &ctx, op.id, ticket_type, &details, None, &status).await?
    {
        return Err(ApiError::BusinessConflict(reason));
    }

    let mut requester_id = optional_nullable_uuid(data, "requester_id")?.flatten();
    let requester_email =
        optional_nullable_mapped_str(data, "requester_email", normalize_email)?.flatten();
    let mut requester_name =
        optional_nullable_mapped_str(data, "requester_name", |s| s.trim().to_string())?.flatten();
    let assignee_id = optional_nullable_uuid(data, "assignee_id")?.flatten();
    let assignee_group_id = optional_nullable_uuid(data, "assignee_group_id")?.flatten();

    if requester_id.is_none() && requester_email.is_none() {
        return Err(ApiError::Validation(
            "either requester_id or requester_email is required".to_string(),
        ));
    }

    if let Some(uid) = requester_id {
        let role = ensure_user_exists(tx, operator.tenant_id, uid, "requester_id").await?;
        if role == "service" && requester_name.is_none() {
            // The workbench does not sync service accounts, so their tickets carry the name.
            requester_name = sqlx::query_scalar(
                "SELECT display_name FROM users WHERE id = $1 AND tenant_id = $2",
            )
            .bind(uid)
            .bind(operator.tenant_id)
            .fetch_optional(&mut **tx)
            .await?;
        }
    } else if let Some(ref email) = requester_email {
        requester_id = sqlx::query_scalar::<_, Uuid>(
            "SELECT id FROM users WHERE tenant_id = $2 AND lower(trim(email)) = $1 LIMIT 1",
        )
        .bind(email)
        .bind(operator.tenant_id)
        .fetch_optional(&mut **tx)
        .await?;
    }

    if let Some(uid) = assignee_id {
        ensure_assignable(tx, operator.tenant_id, uid).await?;
    }
    if let Some(gid) = assignee_group_id {
        ensure_active_group(tx, operator.tenant_id, gid).await?;
    }

    crate::tickets::enforce_tenant_ticket_quota(tx, operator.tenant_id, config.tenant_max_tickets)
        .await?;

    let ticket_key = crate::tickets::next_ticket_key(tx, operator.tenant_id, ticket_type).await?;
    let closed_at = schema.is_closed_status(ticket_type, &status).then(Utc::now);

    let inserted_key: Option<String> = sqlx::query_scalar(
        "INSERT INTO tickets (
             id, ticket_key, ticket_type, title, description, status, priority,
             requester_id, requester_email, requester_name, assignee_id,
             assignee_group_id, details, version, is_archived, closed_at, tenant_id
         )
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, 1, FALSE, $14, $15)
         ON CONFLICT (id) DO NOTHING
         RETURNING ticket_key",
    )
    .bind(op.id)
    .bind(&ticket_key)
    .bind(ticket_type.as_str())
    .bind(&title)
    .bind(&description)
    .bind(&status)
    .bind(&priority)
    .bind(requester_id)
    .bind(&requester_email)
    .bind(&requester_name)
    .bind(assignee_id)
    .bind(assignee_group_id)
    .bind(Value::Object(details.clone()))
    .bind(closed_at)
    .bind(operator.tenant_id)
    .fetch_optional(&mut **tx)
    .await?;

    let final_ticket_key = match inserted_key {
        Some(committed_key) => {
            let mut diffs = Map::new();
            record_created_diff(&mut diffs, "ticket_key", json!(committed_key));
            record_created_diff(&mut diffs, "ticket_type", json!(ticket_type.as_str()));
            record_created_diff(&mut diffs, "title", json!(title));
            record_created_diff(&mut diffs, "description", json!(description));
            record_created_diff(&mut diffs, "status", json!(status));
            record_created_diff(&mut diffs, "priority", json!(priority));
            record_created_diff(&mut diffs, "requester_id", json!(requester_id));
            record_created_diff(&mut diffs, "requester_email", json!(requester_email));
            if let Some(ref name) = requester_name {
                record_created_diff(&mut diffs, "requester_name", json!(name));
            }
            if let Some(uid) = assignee_id {
                record_created_diff(&mut diffs, "assignee_id", json!(uid));
            }
            if let Some(gid) = assignee_group_id {
                record_created_diff(&mut diffs, "assignee_group_id", json!(gid));
            }
            record_created_diff(&mut diffs, "details", Value::Object(details));

            crate::tickets::insert_ticket_audit_log(
                tx,
                op.id,
                operator.user_id,
                "created",
                &Value::Object(diffs),
                request_id,
            )
            .await?;

            emit_ticket_notifications(
                tx,
                schema,
                &TicketNotificationContext {
                    ticket_id: op.id,
                    tenant_id: operator.tenant_id,
                    ticket_key: &committed_key,
                    ticket_type,
                    title: &title,
                    description: &description,
                    actor_id: operator.user_id,
                    current_assignee_id: assignee_id,
                    current_assignee_group_id: assignee_group_id,
                    current_requester_id: requester_id,
                    app_base_url: config.app_base_url.as_deref(),
                    email_config: &config.email_worker,
                    max_recipients_per_event: config.notification_max_recipients_per_event,
                },
                &TicketNotificationChange {
                    ticket_created: true,
                    newly_assigned_user_id: assignee_id,
                    newly_assigned_group_id: assignee_group_id,
                    comment_added: None,
                    priority_escalated: None,
                    status_changed: None,
                },
            )
            .await?;

            approvals::after_status_write(
                tx,
                &ctx,
                op.id,
                ticket_type,
                true,
                &ApprovalEffects::default(),
            )
            .await?;

            committed_key
        }
        None => sqlx::query_scalar::<_, String>(
            "SELECT ticket_key FROM tickets WHERE id = $1 AND tenant_id = $2",
        )
        .bind(op.id)
        .bind(operator.tenant_id)
        .fetch_optional(&mut **tx)
        .await?
        .ok_or(ApiError::NotFound)?,
    };

    ticket_keys.insert(op.id.to_string(), final_ticket_key);
    Ok(())
}

#[derive(Debug, sqlx::FromRow)]
struct TicketLockRow {
    ticket_key: String,
    ticket_type: String,
    version: i32,
    title: String,
    description: String,
    status: String,
    priority: String,
    assignee_id: Option<Uuid>,
    assignee_group_id: Option<Uuid>,
    requester_id: Option<Uuid>,
    requester_email: Option<String>,
    requester_name: Option<String>,
    details: Value,
    is_archived: bool,
    closed_at: Option<DateTime<Utc>>,
}

async fn patch_ticket(
    tx: &mut Transaction<'_, Postgres>,
    schema: &TicketSchemaSnapshot,
    config: &Config,
    operator: TenantUser,
    request_id: Option<&str>,
    op: &CrudOp,
) -> Result<(), ApiError> {
    let data = require_data(op)?;

    // Not `FOR UPDATE`: adding a comment locks the comment limit and then needs the ticket row to
    // exist, while edits that come with a comment do it the other way round.
    let row: TicketLockRow = sqlx::query_as(
        "SELECT ticket_key, ticket_type, version, title, description, status, priority,
                assignee_id, assignee_group_id, requester_id, requester_email, requester_name,
                details, is_archived, closed_at
         FROM tickets
         WHERE id = $1 AND tenant_id = $2
         FOR NO KEY UPDATE",
    )
    .bind(op.id)
    .bind(operator.tenant_id)
    .fetch_optional(&mut **tx)
    .await?
    .ok_or(ApiError::NotFound)?;

    if let Some(raw_tt) = data.get("ticket_type") {
        if raw_tt.as_str() != Some(row.ticket_type.as_str()) {
            return Err(ApiError::Validation(
                "ticket_type is immutable after creation".to_string(),
            ));
        }
    }

    let ticket_type = TicketType::parse(&row.ticket_type)?;
    let expected_version = resolve_expected_version(op, row.version)?;
    let patch = parse_ticket_patch(tx, operator.tenant_id, data).await?;
    let previous = normalize_previous_map(op.previous.as_ref());

    let snapshot = TicketSnapshot {
        version: row.version,
        title: row.title.clone(),
        description: row.description.clone(),
        status: row.status.clone(),
        priority: row.priority.clone(),
        assignee_id: row.assignee_id,
        assignee_group_id: row.assignee_group_id,
        requester_id: row.requester_id,
        requester_email: row.requester_email.clone(),
        requester_name: row.requester_name.clone(),
        details: row.details.as_object().cloned().unwrap_or_default(),
    };

    let mut merged = resolve_ticket_patch(&snapshot, expected_version, &patch, &previous)
        .map_err(|fields| ApiError::Conflict { fields })?
        .into_fields();

    schema.validate_status(ticket_type, &merged.status, Some(&row.status))?;
    schema.validate_priority(&merged.priority, Some(&row.priority))?;
    let mut touched_keys = HashSet::new();
    if let Some(patch_details) = &patch.details {
        for key in patch_details.keys() {
            touched_keys.insert(key.clone());
        }
    }
    for key in merged.details.keys() {
        if merged.details.get(key) != snapshot.details.get(key) {
            touched_keys.insert(key.clone());
        }
    }
    schema.validate_details_for_patch(
        ticket_type,
        &snapshot.details,
        &merged.details,
        &touched_keys,
    )?;

    if merged.requester_id.is_none() && merged.requester_email.is_none() {
        return Err(ApiError::Validation(
            "either requester_id or requester_email is required".to_string(),
        ));
    }

    if merged.field_diffs.is_empty() {
        return Ok(());
    }

    let ctx = ChangeContext {
        schema,
        config,
        tenant_id: operator.tenant_id,
        actor_id: operator.user_id,
        request_id,
    };
    let approval_plan = approvals::plan_patch(
        tx,
        &ctx,
        op.id,
        ticket_type,
        TicketState {
            status: &row.status,
            details: &snapshot.details,
        },
        TicketState {
            status: &merged.status,
            details: &merged.details,
        },
        merged.title != row.title
            || merged.description != row.description
            || merged.details != snapshot.details,
    )
    .await?;
    if approval_plan.status() != merged.status {
        merged.status = approval_plan.status().to_string();
        merged.field_diffs.remove("status");
        if merged.status != row.status {
            merged.field_diffs.insert(
                "status".to_string(),
                json!({ "before": row.status, "after": merged.status }),
            );
        }
    }

    let was_closed = schema.is_closed_status(ticket_type, &row.status);
    let is_closed = schema.is_closed_status(ticket_type, &merged.status);
    let status_changed = row.status != merged.status;

    let (closed_at, is_archived, action) = match (was_closed, is_closed, status_changed) {
        (false, true, _) => (Some(Utc::now()), row.is_archived, "status_changed"),
        (true, false, _) => (None, false, "reopened"),
        (_, true, true) => (
            row.closed_at.or_else(|| Some(Utc::now())),
            row.is_archived,
            "status_changed",
        ),
        (_, _, true) => (row.closed_at, row.is_archived, "status_changed"),
        (_, _, false) => (row.closed_at, row.is_archived, "updated"),
    };

    if row.is_archived && !is_archived {
        merged.field_diffs.insert(
            "is_archived".to_string(),
            json!({ "before": true, "after": false }),
        );
    }

    let merged_details_value = Value::Object(merged.details);
    let mut update_qb = build_patch_ticket_update(
        op.id,
        &row,
        &merged.title,
        &merged.description,
        &merged.status,
        &merged.priority,
        merged.assignee_id,
        merged.assignee_group_id,
        merged.requester_id,
        &merged.requester_email,
        &merged.requester_name,
        &merged_details_value,
        closed_at,
        is_archived,
    );
    update_qb.build().execute(&mut **tx).await?;

    if row.is_archived && !is_archived {
        crate::tickets::unarchive_ticket_relations(tx, op.id).await?;
    }

    crate::tickets::insert_ticket_audit_log(
        tx,
        op.id,
        operator.user_id,
        action,
        &Value::Object(merged.field_diffs),
        request_id,
    )
    .await?;

    let newly_assigned_user_id = if merged.assignee_id != row.assignee_id {
        merged.assignee_id
    } else {
        None
    };
    let newly_assigned_group_id = if merged.assignee_group_id != row.assignee_group_id {
        merged.assignee_group_id
    } else {
        None
    };
    let priority_escalated = if merged.priority != row.priority {
        match (
            schema.priority_display_order(&row.priority),
            schema.priority_display_order(&merged.priority),
        ) {
            (Some(old_order), Some(new_order)) if new_order < old_order => {
                Some((row.priority.as_str(), merged.priority.as_str()))
            }
            _ => None,
        }
    } else {
        None
    };
    emit_ticket_notifications(
        tx,
        schema,
        &TicketNotificationContext {
            ticket_id: op.id,
            tenant_id: operator.tenant_id,
            ticket_key: &row.ticket_key,
            ticket_type,
            title: &merged.title,
            description: &merged.description,
            actor_id: operator.user_id,
            current_assignee_id: merged.assignee_id,
            current_assignee_group_id: merged.assignee_group_id,
            current_requester_id: merged.requester_id,
            app_base_url: config.app_base_url.as_deref(),
            email_config: &config.email_worker,
            max_recipients_per_event: config.notification_max_recipients_per_event,
        },
        &TicketNotificationChange {
            ticket_created: false,
            newly_assigned_user_id,
            newly_assigned_group_id,
            comment_added: None,
            priority_escalated,
            status_changed: status_changed.then_some((row.status.as_str(), merged.status.as_str())),
        },
    )
    .await?;

    approvals::after_status_write(
        tx,
        &ctx,
        op.id,
        ticket_type,
        status_changed,
        approval_plan.effects(),
    )
    .await
}

#[allow(clippy::too_many_arguments)]
fn build_patch_ticket_update<'a>(
    ticket_id: Uuid,
    current: &TicketLockRow,
    title: &'a str,
    description: &'a str,
    status: &'a str,
    priority: &'a str,
    assignee_id: Option<Uuid>,
    assignee_group_id: Option<Uuid>,
    requester_id: Option<Uuid>,
    requester_email: &'a Option<String>,
    requester_name: &'a Option<String>,
    details: &'a Value,
    closed_at: Option<DateTime<Utc>>,
    is_archived: bool,
) -> QueryBuilder<'a, Postgres> {
    // Only bind columns whose values changed so PostgreSQL reuses existing TOAST pointers for
    // untouched large columns such as `description` and `details` without writing extra WAL.
    let mut qb = QueryBuilder::<Postgres>::new("UPDATE tickets SET ");
    if title != current.title {
        qb.push("title = ").push_bind(title).push(", ");
    }
    if description != current.description {
        qb.push("description = ").push_bind(description).push(", ");
    }
    if status != current.status {
        qb.push("status = ").push_bind(status).push(", ");
    }
    if priority != current.priority {
        qb.push("priority = ").push_bind(priority).push(", ");
    }
    if assignee_id != current.assignee_id {
        qb.push("assignee_id = ").push_bind(assignee_id).push(", ");
    }
    if assignee_group_id != current.assignee_group_id {
        qb.push("assignee_group_id = ")
            .push_bind(assignee_group_id)
            .push(", ");
    }
    if requester_id != current.requester_id {
        qb.push("requester_id = ")
            .push_bind(requester_id)
            .push(", ");
    }
    if *requester_email != current.requester_email {
        qb.push("requester_email = ")
            .push_bind(requester_email.as_deref())
            .push(", ");
    }
    if *requester_name != current.requester_name {
        qb.push("requester_name = ")
            .push_bind(requester_name.as_deref())
            .push(", ");
    }
    if *details != current.details {
        qb.push("details = ").push_bind(details).push(", ");
    }
    if closed_at != current.closed_at {
        qb.push("closed_at = ").push_bind(closed_at).push(", ");
    }
    if is_archived != current.is_archived {
        qb.push("is_archived = ").push_bind(is_archived).push(", ");
    }
    qb.push("version = version + 1, updated_at = NOW() WHERE id = ")
        .push_bind(ticket_id);
    qb
}

async fn parse_ticket_patch(
    tx: &mut Transaction<'_, Postgres>,
    tenant_id: Uuid,
    data: &Map<String, Value>,
) -> Result<TicketPatch, ApiError> {
    let title = if data.contains_key("title") {
        let trimmed = require_non_empty_trimmed_str(data, "title")?;
        validate_ticket_title(&trimmed)?;
        Some(trimmed)
    } else {
        None
    };

    let description = if let Some(val) = data.get("description") {
        let s = val
            .as_str()
            .ok_or_else(|| ApiError::Validation("description must be a string".to_string()))?;
        validate_ticket_description(s)?;
        Some(s.to_string())
    } else {
        None
    };

    let status = if data.contains_key("status") {
        let s = require_str(data, "status")?;
        Some(s.to_string())
    } else {
        None
    };

    let priority = if data.contains_key("priority") {
        let s = require_str(data, "priority")?;
        Some(s.to_string())
    } else {
        None
    };

    let assignee_id = optional_nullable_uuid(data, "assignee_id")?;
    if let Some(Some(uid)) = assignee_id {
        ensure_assignable(tx, tenant_id, uid).await?;
    }

    let assignee_group_id = optional_nullable_uuid(data, "assignee_group_id")?;
    if let Some(Some(gid)) = assignee_group_id {
        ensure_active_group(tx, tenant_id, gid).await?;
    }

    let requester_id = optional_nullable_uuid(data, "requester_id")?;
    if let Some(Some(uid)) = requester_id {
        ensure_user_exists(tx, tenant_id, uid, "requester_id").await?;
    }

    let requester_email = optional_nullable_mapped_str(data, "requester_email", normalize_email)?;
    let requester_name =
        optional_nullable_mapped_str(data, "requester_name", |s| s.trim().to_string())?;

    let details = if let Some(val) = data.get("details") {
        let map = parse_details_value(val).ok_or_else(|| {
            ApiError::Validation(
                "details must be a JSON object or JSON-encoded object string".to_string(),
            )
        })?;
        Some(map)
    } else {
        None
    };

    Ok(TicketPatch {
        title,
        description,
        status,
        priority,
        assignee_id,
        assignee_group_id,
        requester_id,
        requester_email,
        requester_name,
        details,
    })
}

fn resolve_expected_version(op: &CrudOp, current_version: i32) -> Result<i32, ApiError> {
    if let Some(version) = op.expected_version {
        return Ok(version);
    }

    if let Some(prev) = &op.previous {
        if let Some(ver_val) = prev.get("version") {
            match ver_val {
                Value::Null => {}
                Value::Number(n) => {
                    let parsed =
                        n.as_i64()
                            .and_then(|v| i32::try_from(v).ok())
                            .ok_or_else(|| {
                                ApiError::Validation(
                                    "previous.version must be a valid 32-bit integer".to_string(),
                                )
                            })?;
                    return Ok(parsed);
                }
                Value::String(s) => {
                    let parsed = s.trim().parse::<i32>().map_err(|_| {
                        ApiError::Validation(
                            "previous.version string must be a valid integer".to_string(),
                        )
                    })?;
                    return Ok(parsed);
                }
                _ => {
                    return Err(ApiError::Validation(
                        "previous.version must be an integer or numeric string".to_string(),
                    ));
                }
            }
        }
    }

    Ok(current_version.saturating_sub(1))
}

fn normalize_previous_map(previous: Option<&Map<String, Value>>) -> Map<String, Value> {
    let mut map = previous.cloned().unwrap_or_default();
    if let Some(Value::String(raw_email)) = map.get("requester_email").cloned() {
        let normalized = normalize_email(&raw_email);
        if normalized.is_empty() {
            map.insert("requester_email".to_string(), Value::Null);
        } else {
            map.insert("requester_email".to_string(), Value::String(normalized));
        }
    }
    map
}

#[derive(Debug, sqlx::FromRow)]
struct CommentTicketMetaRow {
    ticket_key: String,
    ticket_type: String,
    title: String,
    description: String,
    assignee_id: Option<Uuid>,
    assignee_group_id: Option<Uuid>,
    requester_id: Option<Uuid>,
    is_archived: bool,
}

async fn put_comment(
    tx: &mut Transaction<'_, Postgres>,
    schema: &TicketSchemaSnapshot,
    config: &Config,
    operator: TenantUser,
    request_id: Option<&str>,
    op: &CrudOp,
) -> Result<(), ApiError> {
    let exists: bool =
        sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM ticket_comments WHERE id = $1)")
            .bind(op.id)
            .fetch_one(&mut **tx)
            .await?;
    if exists {
        return Ok(());
    }

    let data = require_data(op)?;
    let ticket_id = require_uuid(data, "ticket_id")?;
    let visibility = CommentVisibility::parse(require_str(data, "visibility")?)?;
    let body = require_non_empty_trimmed_str(data, "body")?;
    validate_comment_body(&body)?;

    let ticket: CommentTicketMetaRow = sqlx::query_as(
        "SELECT ticket_key, ticket_type, title, description,
                assignee_id, assignee_group_id, requester_id, is_archived
         FROM tickets
         WHERE id = $1 AND tenant_id = $2",
    )
    .bind(ticket_id)
    .bind(operator.tenant_id)
    .fetch_optional(&mut **tx)
    .await?
    .ok_or(ApiError::NotFound)?;

    crate::tickets::enforce_ticket_comment_quota(
        tx,
        operator.tenant_id,
        ticket_id,
        config.tenant_max_comments_per_ticket,
    )
    .await?;

    let inserted_id: Option<Uuid> = sqlx::query_scalar(
        "INSERT INTO ticket_comments (id, ticket_id, author_id, visibility, body, is_archived, tenant_id)
         VALUES ($1, $2, $3, $4, $5, $6, $7)
         ON CONFLICT (id) DO NOTHING
         RETURNING id",
    )
    .bind(op.id)
    .bind(ticket_id)
    .bind(operator.user_id)
    .bind(visibility.as_str())
    .bind(&body)
    .bind(ticket.is_archived)
    .bind(operator.tenant_id)
    .fetch_optional(&mut **tx)
    .await?;

    if inserted_id.is_some() {
        let diffs = json!({
            "comment_id": { "before": null, "after": op.id },
            "visibility": { "before": null, "after": visibility.as_str() },
            "body": { "before": null, "after": body }
        });
        crate::tickets::insert_ticket_audit_log(
            tx,
            ticket_id,
            operator.user_id,
            "comment_added",
            &diffs,
            request_id,
        )
        .await?;

        let ticket_type = TicketType::parse(&ticket.ticket_type)?;
        emit_ticket_notifications(
            tx,
            schema,
            &TicketNotificationContext {
                ticket_id,
                tenant_id: operator.tenant_id,
                ticket_key: &ticket.ticket_key,
                ticket_type,
                title: &ticket.title,
                description: &ticket.description,
                actor_id: operator.user_id,
                current_assignee_id: ticket.assignee_id,
                current_assignee_group_id: ticket.assignee_group_id,
                current_requester_id: ticket.requester_id,
                app_base_url: config.app_base_url.as_deref(),
                email_config: &config.email_worker,
                max_recipients_per_event: config.notification_max_recipients_per_event,
            },
            &TicketNotificationChange {
                ticket_created: false,
                newly_assigned_user_id: None,
                newly_assigned_group_id: None,
                comment_added: Some((visibility, &body)),
                priority_escalated: None,
                status_changed: None,
            },
        )
        .await?;
    }

    Ok(())
}

#[derive(Debug, sqlx::FromRow)]
struct CommentLockRow {
    ticket_id: Uuid,
    author_id: Uuid,
    visibility: String,
    body: String,
}

async fn patch_comment(
    tx: &mut Transaction<'_, Postgres>,
    operator: TenantUser,
    request_id: Option<&str>,
    op: &CrudOp,
) -> Result<(), ApiError> {
    let data = require_data(op)?;

    let row: CommentLockRow = sqlx::query_as(
        "SELECT ticket_id, author_id, visibility, body
         FROM ticket_comments
         WHERE id = $1 AND tenant_id = $2
         FOR UPDATE",
    )
    .bind(op.id)
    .bind(operator.tenant_id)
    .fetch_optional(&mut **tx)
    .await?
    .ok_or(ApiError::NotFound)?;

    if row.author_id != operator.user_id {
        return Err(ApiError::Forbidden);
    }

    if data.contains_key("visibility") {
        let current_vis = CommentVisibility::parse(&row.visibility)?;
        let requested_vis = CommentVisibility::parse(require_str(data, "visibility")?)?;
        validate_visibility_unchanged(current_vis, requested_vis)?;
    }

    if data.contains_key("ticket_id") && require_uuid(data, "ticket_id")? != row.ticket_id {
        return Err(ApiError::Validation(
            "comment ticket_id cannot be changed".to_string(),
        ));
    }

    if data.contains_key("author_id") && require_uuid(data, "author_id")? != row.author_id {
        return Err(ApiError::Validation(
            "comment author_id cannot be changed".to_string(),
        ));
    }

    if !data.contains_key("body") {
        return Ok(());
    }

    let new_body = require_non_empty_trimmed_str(data, "body")?;
    validate_comment_body(&new_body)?;
    if new_body == row.body {
        return Ok(());
    }

    sqlx::query(
        "UPDATE ticket_comments
         SET body = $2, updated_at = NOW()
         WHERE id = $1",
    )
    .bind(op.id)
    .bind(&new_body)
    .execute(&mut **tx)
    .await?;

    let diffs = json!({
        "body": { "before": row.body, "after": new_body }
    });
    crate::tickets::insert_ticket_audit_log(
        tx,
        row.ticket_id,
        operator.user_id,
        "comment_edited",
        &diffs,
        request_id,
    )
    .await?;

    Ok(())
}

async fn put_link(
    tx: &mut Transaction<'_, Postgres>,
    operator: TenantUser,
    request_id: Option<&str>,
    op: &CrudOp,
) -> Result<(), ApiError> {
    let exists_by_id: bool =
        sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM ticket_links WHERE id = $1)")
            .bind(op.id)
            .fetch_one(&mut **tx)
            .await?;
    if exists_by_id {
        return Ok(());
    }

    let data = require_data(op)?;
    let source_ticket_id = require_uuid(data, "source_ticket_id")?;
    let target_ticket_id = require_uuid(data, "target_ticket_id")?;
    let link_type = LinkType::parse(require_str(data, "link_type")?)?;
    validate_not_self_link(source_ticket_id, target_ticket_id)?;

    let endpoints: Vec<(Uuid, bool)> =
        sqlx::query_as("SELECT id, is_archived FROM tickets WHERE id = ANY($1) AND tenant_id = $2")
            .bind(&[source_ticket_id, target_ticket_id][..])
            .bind(operator.tenant_id)
            .fetch_all(&mut **tx)
            .await?;
    if endpoints.len() != 2 {
        return Err(ApiError::NotFound);
    }

    let exists_by_tuple: bool = sqlx::query_scalar(
        "SELECT EXISTS (
             SELECT 1 FROM ticket_links
             WHERE source_ticket_id = $1 AND target_ticket_id = $2 AND link_type = $3
         )",
    )
    .bind(source_ticket_id)
    .bind(target_ticket_id)
    .bind(link_type.as_str())
    .fetch_one(&mut **tx)
    .await?;
    if exists_by_tuple {
        return Ok(());
    }

    let both_archived = endpoints.iter().all(|(_, archived)| *archived);
    let inserted_id: Option<Uuid> = sqlx::query_scalar(
        "INSERT INTO ticket_links (
             id, source_ticket_id, target_ticket_id, link_type, created_by, is_archived, tenant_id
         )
         VALUES ($1, $2, $3, $4, $5, $6, $7)
         ON CONFLICT DO NOTHING
         RETURNING id",
    )
    .bind(op.id)
    .bind(source_ticket_id)
    .bind(target_ticket_id)
    .bind(link_type.as_str())
    .bind(operator.user_id)
    .bind(both_archived)
    .bind(operator.tenant_id)
    .fetch_optional(&mut **tx)
    .await?;

    if inserted_id.is_some() {
        let diffs = json!({
            "link_id": { "before": null, "after": op.id },
            "target_ticket_id": { "before": null, "after": target_ticket_id },
            "link_type": { "before": null, "after": link_type.as_str() }
        });
        crate::tickets::insert_ticket_audit_log(
            tx,
            source_ticket_id,
            operator.user_id,
            "link_added",
            &diffs,
            request_id,
        )
        .await?;
    }

    Ok(())
}

async fn put_watcher(
    tx: &mut Transaction<'_, Postgres>,
    operator: TenantUser,
    request_id: Option<&str>,
    op: &CrudOp,
) -> Result<(), ApiError> {
    // Replayed uploads keep their client-generated ID: treat them as already applied.
    let exists_by_id: bool =
        sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM ticket_watchers WHERE id = $1)")
            .bind(op.id)
            .fetch_one(&mut **tx)
            .await?;
    if exists_by_id {
        return Ok(());
    }

    // Operators only watch tickets themselves: participants are managed by the ticket's
    // requester in the portal, and other operators' watches are theirs to change.
    let data = require_data(op)?;
    if require_str(data, "role")? != "watcher" || require_uuid(data, "user_id")? != operator.user_id
    {
        return Err(ApiError::Forbidden);
    }
    crate::tickets::watchers::add_ticket_watcher(
        tx,
        op.id,
        require_uuid(data, "ticket_id")?,
        operator.user_id,
        operator.user_id,
        request_id,
    )
    .await
}

/// Remove the operator's own watch; any other `ticket_watchers` row is forbidden.
async fn delete_watcher(
    tx: &mut Transaction<'_, Postgres>,
    operator: TenantUser,
    request_id: Option<&str>,
    op: &CrudOp,
) -> Result<(), ApiError> {
    let row: Option<(Option<Uuid>, String)> =
        sqlx::query_as("SELECT user_id, role FROM ticket_watchers WHERE id = $1 FOR UPDATE")
            .bind(op.id)
            .fetch_optional(&mut **tx)
            .await?;
    match row {
        // Already gone (replayed upload): nothing to do.
        None => Ok(()),
        Some((user_id, role)) if user_id == Some(operator.user_id) && role == "watcher" => {
            crate::tickets::watchers::delete_ticket_watcher(tx, op.id, operator.user_id, request_id)
                .await
        }
        Some(_) => Err(ApiError::Forbidden),
    }
}

#[derive(Debug, sqlx::FromRow)]
struct LinkLockRow {
    source_ticket_id: Uuid,
    target_ticket_id: Uuid,
    link_type: String,
}

async fn delete_link(
    tx: &mut Transaction<'_, Postgres>,
    operator: TenantUser,
    request_id: Option<&str>,
    op: &CrudOp,
) -> Result<(), ApiError> {
    let row: Option<LinkLockRow> = sqlx::query_as(
        "SELECT source_ticket_id, target_ticket_id, link_type
         FROM ticket_links
         WHERE id = $1 AND tenant_id = $2
         FOR UPDATE",
    )
    .bind(op.id)
    .bind(operator.tenant_id)
    .fetch_optional(&mut **tx)
    .await?;

    let Some(link) = row else {
        return Ok(());
    };

    sqlx::query("DELETE FROM ticket_links WHERE id = $1")
        .bind(op.id)
        .execute(&mut **tx)
        .await?;

    let diffs = json!({
        "link_id": { "before": op.id, "after": null },
        "target_ticket_id": { "before": link.target_ticket_id, "after": null },
        "link_type": { "before": link.link_type, "after": null }
    });
    crate::tickets::insert_ticket_audit_log(
        tx,
        link.source_ticket_id,
        operator.user_id,
        "link_removed",
        &diffs,
        request_id,
    )
    .await?;

    Ok(())
}

/// Check that tickets can be assigned to a user: anyone of the tenant but service accounts.
pub(crate) async fn ensure_assignable(
    tx: &mut Transaction<'_, Postgres>,
    tenant_id: Uuid,
    user_id: Uuid,
) -> Result<(), ApiError> {
    if ensure_user_exists(tx, tenant_id, user_id, "assignee_id").await? == "service" {
        return Err(ApiError::Validation(format!(
            "referenced assignee_id '{user_id}' is a service account"
        )));
    }
    Ok(())
}

/// Check that the tenant has a user, and return the user's role.
async fn ensure_user_exists(
    tx: &mut Transaction<'_, Postgres>,
    tenant_id: Uuid,
    user_id: Uuid,
    field_name: &str,
) -> Result<String, ApiError> {
    sqlx::query_scalar("SELECT role FROM users WHERE id = $1 AND tenant_id = $2")
        .bind(user_id)
        .bind(tenant_id)
        .fetch_optional(&mut **tx)
        .await?
        .ok_or_else(|| {
            ApiError::Validation(format!(
                "referenced {field_name} '{user_id}' does not exist"
            ))
        })
}

pub(crate) async fn ensure_active_group(
    tx: &mut Transaction<'_, Postgres>,
    tenant_id: Uuid,
    group_id: Uuid,
) -> Result<(), ApiError> {
    let active: Option<bool> =
        sqlx::query_scalar("SELECT is_active FROM user_groups WHERE id = $1 AND tenant_id = $2")
            .bind(group_id)
            .bind(tenant_id)
            .fetch_optional(&mut **tx)
            .await?;
    match active {
        Some(true) => Ok(()),
        Some(false) => Err(ApiError::Validation(format!(
            "referenced assignee_group_id '{group_id}' is inactive"
        ))),
        None => Err(ApiError::Validation(format!(
            "referenced assignee_group_id '{group_id}' does not exist"
        ))),
    }
}

fn record_created_diff(diffs: &mut Map<String, Value>, field: &str, value: Value) {
    diffs.insert(field.to_string(), json!({ "before": null, "after": value }));
}

fn deserialize_opt_i32<'de, D>(deserializer: D) -> Result<Option<i32>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let opt = Option::<Value>::deserialize(deserializer)?;
    match opt {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Number(n)) => n
            .as_i64()
            .and_then(|v| i32::try_from(v).ok())
            .map(Some)
            .ok_or_else(|| serde::de::Error::custom("expected 32-bit integer")),
        Some(Value::String(s)) => s
            .trim()
            .parse::<i32>()
            .map(Some)
            .map_err(|_| serde::de::Error::custom("expected integer string")),
        Some(_) => Err(serde::de::Error::custom("expected integer or string")),
    }
}

fn require_data(op: &CrudOp) -> Result<&Map<String, Value>, ApiError> {
    op.data.as_ref().ok_or_else(|| {
        ApiError::Validation(format!("missing 'data' object for {} {}", op.op, op.table))
    })
}

fn require_str<'a>(map: &'a Map<String, Value>, key: &str) -> Result<&'a str, ApiError> {
    map.get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| ApiError::Validation(format!("'{key}' must be a string")))
}

fn require_non_empty_trimmed_str(map: &Map<String, Value>, key: &str) -> Result<String, ApiError> {
    let raw = require_str(map, key)?;
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(ApiError::Validation(format!("'{key}' must not be empty")));
    }
    Ok(trimmed.to_string())
}

fn optional_str_default(
    map: &Map<String, Value>,
    key: &str,
    default: &str,
) -> Result<String, ApiError> {
    match map.get(key) {
        None | Some(Value::Null) => Ok(default.to_string()),
        Some(Value::String(s)) => Ok(s.clone()),
        Some(_) => Err(ApiError::Validation(format!("'{key}' must be a string"))),
    }
}

fn require_uuid(map: &Map<String, Value>, key: &str) -> Result<Uuid, ApiError> {
    let raw = require_str(map, key)?;
    Uuid::parse_str(raw.trim())
        .map_err(|_| ApiError::Validation(format!("'{key}' must be a valid UUID")))
}

fn optional_nullable_uuid(
    map: &Map<String, Value>,
    key: &str,
) -> Result<Option<Option<Uuid>>, ApiError> {
    match map.get(key) {
        None => Ok(None),
        Some(Value::Null) => Ok(Some(None)),
        Some(Value::String(s)) => {
            let trimmed = s.trim();
            if trimmed.is_empty() {
                Ok(Some(None))
            } else {
                let parsed = Uuid::parse_str(trimmed)
                    .map_err(|_| ApiError::Validation(format!("'{key}' must be a valid UUID")))?;
                Ok(Some(Some(parsed)))
            }
        }
        Some(_) => Err(ApiError::Validation(format!(
            "'{key}' must be a UUID string or null"
        ))),
    }
}

fn optional_nullable_mapped_str<F>(
    map: &Map<String, Value>,
    key: &str,
    map_fn: F,
) -> Result<Option<Option<String>>, ApiError>
where
    F: FnOnce(&str) -> String,
{
    match map.get(key) {
        None => Ok(None),
        Some(Value::Null) => Ok(Some(None)),
        Some(Value::String(s)) => {
            let mapped = map_fn(s);
            if mapped.is_empty() {
                Ok(Some(None))
            } else {
                Ok(Some(Some(mapped)))
            }
        }
        Some(_) => Err(ApiError::Validation(format!(
            "'{key}' must be a string or null"
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn build_patch_ticket_update_omits_unchanged_columns_such_as_description() {
        let ticket_id = Uuid::now_v7();
        let current = TicketLockRow {
            ticket_key: "INC-1".to_string(),
            ticket_type: "incident".to_string(),
            version: 1,
            title: "Original title".to_string(),
            description: "x".repeat(40_000),
            status: "new".to_string(),
            priority: "medium".to_string(),
            assignee_id: None,
            assignee_group_id: None,
            requester_id: None,
            requester_email: Some("req@example.com".to_string()),
            requester_name: None,
            details: json!({ "impact": "checkout" }),
            is_archived: false,
            closed_at: None,
        };

        let details = current.details.clone();
        let qb = build_patch_ticket_update(
            ticket_id,
            &current,
            "Updated title",
            &current.description,
            &current.status,
            &current.priority,
            current.assignee_id,
            current.assignee_group_id,
            current.requester_id,
            &current.requester_email,
            &current.requester_name,
            &details,
            current.closed_at,
            current.is_archived,
        );
        let sql = qb.sql();
        assert!(sql.contains("title = $1"), "unexpected SQL: {sql}");
        assert!(
            !sql.contains("description ="),
            "unchanged description must not be rebound: {sql}"
        );
        assert!(
            !sql.contains("details ="),
            "unchanged details must not be rebound: {sql}"
        );
        assert!(sql.contains("version = version + 1, updated_at = NOW() WHERE id = $2"));
    }
}
