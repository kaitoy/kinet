//! Runtime-customizable ticket field definitions, selectable options, and dynamic validation.

/// HTTP route handlers for schema inspection, admin customization, and audit logs.
pub mod routes;

pub use routes::router;

use std::collections::{HashMap, HashSet};
use std::fmt;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::domain::ticket::{
    is_valid_iso8601, validate_details_json_size, MAX_DETAIL_TEXTAREA_CHARS, MAX_DETAIL_TEXT_CHARS,
};
use crate::domain::TicketType;
use crate::error::ApiError;

/// Maximum number of ticket field definitions (system + custom) allowed per tenant.
pub const MAX_SCHEMA_FIELDS_PER_TENANT: i64 = 100;

/// Maximum number of selectable options allowed on a single `select` or `multi_select` field.
pub const MAX_SCHEMA_OPTIONS_PER_FIELD: usize = 200;

/// Maximum character length allowed for a `text` field's configured `default_value`.
pub const MAX_TEXT_DEFAULT_VALUE_CHARS: usize = 500;

/// Maximum character length allowed for a `textarea` field's configured `default_value`.
pub const MAX_TEXTAREA_DEFAULT_VALUE_CHARS: usize = 4_000;

/// Maximum serialized JSON byte length allowed for any field's configured `default_value` (4 KiB).
pub const MAX_DEFAULT_VALUE_JSON_BYTES: usize = 4 * 1024;

const RESERVED_DETAIL_FIELD_KEYS: &[&str] = &[
    "id",
    "ticket_key",
    "ticket_type",
    "title",
    "description",
    "status",
    "priority",
    "requester_id",
    "requester_email",
    "requester_name",
    "assignee_id",
    "assignee_group_id",
    "details",
    "version",
    "is_archived",
    "created_at",
    "updated_at",
    "closed_at",
];

/// Scope determining whether a ticket field applies globally or to a specific ticket type.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum FieldScope {
    Global,
    Incident,
    ChangeRequest,
    Inquiry,
    Problem,
    Release,
    Request,
}

impl FieldScope {
    /// Parse a snake_case scope string into [`FieldScope`].
    pub fn parse(raw: &str) -> Result<Self, ApiError> {
        match raw {
            "global" => Ok(Self::Global),
            "incident" => Ok(Self::Incident),
            "change_request" => Ok(Self::ChangeRequest),
            "inquiry" => Ok(Self::Inquiry),
            "problem" => Ok(Self::Problem),
            "release" => Ok(Self::Release),
            "request" => Ok(Self::Request),
            other => Err(ApiError::Validation(format!(
                "invalid field scope '{other}'"
            ))),
        }
    }

    /// Return the snake_case wire representation of this scope.
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::Global => "global",
            Self::Incident => "incident",
            Self::ChangeRequest => "change_request",
            Self::Inquiry => "inquiry",
            Self::Problem => "problem",
            Self::Release => "release",
            Self::Request => "request",
        }
    }

    /// Return whether this scope applies to the given [`TicketType`].
    pub fn matches_ticket_type(&self, ticket_type: TicketType) -> bool {
        *self == Self::Global || *self == Self::from_ticket_type(ticket_type)
    }

    /// Convert a [`TicketType`] to its matching per-type [`FieldScope`].
    pub const fn from_ticket_type(ticket_type: TicketType) -> Self {
        match ticket_type {
            TicketType::Incident => Self::Incident,
            TicketType::ChangeRequest => Self::ChangeRequest,
            TicketType::Inquiry => Self::Inquiry,
            TicketType::Problem => Self::Problem,
            TicketType::Release => Self::Release,
            TicketType::Request => Self::Request,
        }
    }
}

impl fmt::Display for FieldScope {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Supported input and value types for customizable ticket fields.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum FieldKind {
    Text,
    Textarea,
    Select,
    MultiSelect,
    Number,
    Datetime,
    Boolean,
}

impl FieldKind {
    /// Parse a snake_case field kind string into [`FieldKind`].
    pub fn parse(raw: &str) -> Result<Self, ApiError> {
        match raw {
            "text" => Ok(Self::Text),
            "textarea" => Ok(Self::Textarea),
            "select" => Ok(Self::Select),
            "multi_select" => Ok(Self::MultiSelect),
            "number" => Ok(Self::Number),
            "datetime" => Ok(Self::Datetime),
            "boolean" => Ok(Self::Boolean),
            other => Err(ApiError::Validation(format!(
                "invalid field kind '{other}'"
            ))),
        }
    }

    /// Return the snake_case wire representation of this field kind.
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::Text => "text",
            Self::Textarea => "textarea",
            Self::Select => "select",
            Self::MultiSelect => "multi_select",
            Self::Number => "number",
            Self::Datetime => "datetime",
            Self::Boolean => "boolean",
        }
    }

    /// Return whether fields of this kind carry selectable options in `ticket_field_options`.
    pub const fn has_options(&self) -> bool {
        matches!(self, Self::Select | Self::MultiSelect)
    }
}

/// Storage backing target for a ticket field definition.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum StorageKind {
    Status,
    Priority,
    Detail,
}

impl StorageKind {
    /// Parse a snake_case storage kind string into [`StorageKind`].
    pub fn parse(raw: &str) -> Result<Self, ApiError> {
        match raw {
            "status" => Ok(Self::Status),
            "priority" => Ok(Self::Priority),
            "detail" => Ok(Self::Detail),
            other => Err(ApiError::Validation(format!(
                "invalid storage kind '{other}'"
            ))),
        }
    }

    /// Return the snake_case wire representation of this storage kind.
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::Status => "status",
            Self::Priority => "priority",
            Self::Detail => "detail",
        }
    }
}

/// Selectable option belonging to a `select` or `multi_select` field definition.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, sqlx::FromRow, ToSchema)]
pub struct FieldOptionRecord {
    pub id: Uuid,
    pub field_definition_id: Uuid,
    pub option_key: String,
    pub label: String,
    pub description: Option<String>,
    pub display_order: i32,
    pub is_active: bool,
    pub is_closed: bool,
    pub is_initial: bool,
    pub is_reopen_target: bool,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// Field definition row persisted in `ticket_field_definitions`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, sqlx::FromRow, ToSchema)]
pub struct FieldDefinitionRecord {
    pub id: Uuid,
    pub field_key: String,
    pub label: String,
    pub scope: String,
    pub field_kind: String,
    pub storage_kind: String,
    pub is_system: bool,
    pub is_required: bool,
    pub default_value: Option<Value>,
    pub placeholder: Option<String>,
    pub display_order: i32,
    pub requester_visible: bool,
    pub is_active: bool,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// Field definition enriched with its ordered selectable options.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct FieldWithOptions {
    #[serde(flatten)]
    pub definition: FieldDefinitionRecord,
    pub options: Vec<FieldOptionRecord>,
}

/// Authoritative in-memory snapshot of all ticket field definitions and options loaded from PostgreSQL.
#[derive(Debug, Clone, Default)]
pub struct TicketSchemaSnapshot {
    fields: Vec<FieldWithOptions>,
}

/// Validate a custom `details` field key against snake_case syntax (`^[a-z][a-z0-9_]{0,63}$`)
/// and reserved ticket column names.
pub fn validate_field_key(key: &str) -> Result<(), ApiError> {
    if key.is_empty() || key.len() > 64 {
        return Err(ApiError::Validation(
            "field_key must be 1..=64 characters".to_string(),
        ));
    }
    let bytes = key.as_bytes();
    if !bytes[0].is_ascii_lowercase() {
        return Err(ApiError::Validation(
            "field_key must start with a lowercase ASCII letter".to_string(),
        ));
    }
    if !bytes
        .iter()
        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'_')
    {
        return Err(ApiError::Validation(
            "field_key may only contain lowercase ASCII letters, digits, and underscores"
                .to_string(),
        ));
    }
    if RESERVED_DETAIL_FIELD_KEYS.contains(&key) {
        return Err(ApiError::Validation(format!(
            "field_key '{key}' is reserved for a core ticket column"
        )));
    }
    Ok(())
}

/// Validate a selectable option key against slug syntax (`^[a-z0-9][a-z0-9_-]{0,63}$`).
pub fn validate_option_key(key: &str) -> Result<(), ApiError> {
    if key.is_empty() || key.len() > 64 {
        return Err(ApiError::Validation(
            "option_key must be 1..=64 characters".to_string(),
        ));
    }
    let bytes = key.as_bytes();
    if !(bytes[0].is_ascii_lowercase() || bytes[0].is_ascii_digit()) {
        return Err(ApiError::Validation(
            "option_key must start with a lowercase ASCII letter or digit".to_string(),
        ));
    }
    if !bytes
        .iter()
        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'_' || *b == b'-')
    {
        return Err(ApiError::Validation(
            "option_key may only contain lowercase ASCII letters, digits, underscores, and hyphens"
                .to_string(),
        ));
    }
    Ok(())
}

/// Validate a configured `default_value` JSON value against `kind`, size bounds, and currently active option keys.
pub fn validate_default_value(
    kind: FieldKind,
    value: &Value,
    active_option_keys: &[&str],
) -> Result<(), ApiError> {
    if value.is_null() {
        return Ok(());
    }
    let serialized_len = serde_json::to_vec(value)
        .map(|bytes| bytes.len())
        .unwrap_or(usize::MAX);
    if serialized_len > MAX_DEFAULT_VALUE_JSON_BYTES {
        return Err(ApiError::Validation(format!(
            "default_value must be at most {MAX_DEFAULT_VALUE_JSON_BYTES} bytes when serialized"
        )));
    }
    match kind {
        FieldKind::Text => {
            if let Some(s) = value.as_str() {
                if s.chars().count() > MAX_TEXT_DEFAULT_VALUE_CHARS {
                    return Err(ApiError::Validation(format!(
                        "default_value for text fields must be at most {MAX_TEXT_DEFAULT_VALUE_CHARS} characters"
                    )));
                }
            }
        }
        FieldKind::Textarea => {
            if let Some(s) = value.as_str() {
                if s.chars().count() > MAX_TEXTAREA_DEFAULT_VALUE_CHARS {
                    return Err(ApiError::Validation(format!(
                        "default_value for textarea fields must be at most {MAX_TEXTAREA_DEFAULT_VALUE_CHARS} characters"
                    )));
                }
            }
        }
        _ => {}
    }
    validate_typed_value(
        "default_value",
        kind,
        value,
        active_option_keys,
        &HashSet::new(),
        false,
    )
}

fn validate_typed_value(
    field_key: &str,
    kind: FieldKind,
    value: &Value,
    active_option_keys: &[&str],
    grandfathered_multi_keys: &HashSet<String>,
    require_non_empty: bool,
) -> Result<(), ApiError> {
    match kind {
        FieldKind::Text | FieldKind::Textarea => {
            let Some(s) = value.as_str() else {
                return Err(ApiError::Validation(format!(
                    "field '{field_key}' must be a string"
                )));
            };
            if require_non_empty && s.trim().is_empty() {
                return Err(ApiError::Validation(format!(
                    "required field '{field_key}' must not be empty"
                )));
            }
            let max_chars = match kind {
                FieldKind::Text => MAX_DETAIL_TEXT_CHARS,
                FieldKind::Textarea => MAX_DETAIL_TEXTAREA_CHARS,
                _ => unreachable!(),
            };
            if s.chars().count() > max_chars {
                return Err(ApiError::Validation(format!(
                    "field '{field_key}' must be at most {max_chars} characters"
                )));
            }
            Ok(())
        }
        FieldKind::Select => {
            let Some(s) = value.as_str() else {
                return Err(ApiError::Validation(format!(
                    "field '{field_key}' must be a string option key"
                )));
            };
            if active_option_keys.contains(&s) {
                Ok(())
            } else {
                Err(ApiError::Validation(format!(
                    "field '{field_key}' has invalid or inactive value '{s}'"
                )))
            }
        }
        FieldKind::MultiSelect => {
            let Some(items) = value.as_array() else {
                return Err(ApiError::Validation(format!(
                    "field '{field_key}' must be an array of option keys"
                )));
            };
            if items.len() > MAX_SCHEMA_OPTIONS_PER_FIELD {
                return Err(ApiError::Validation(format!(
                    "field '{field_key}' must select at most {MAX_SCHEMA_OPTIONS_PER_FIELD} options"
                )));
            }
            if require_non_empty && items.is_empty() {
                return Err(ApiError::Validation(format!(
                    "required field '{field_key}' must select at least one option"
                )));
            }
            let active_option_set: HashSet<&str> = active_option_keys.iter().copied().collect();
            let mut seen = HashSet::with_capacity(items.len());
            for item in items {
                let Some(s) = item.as_str() else {
                    return Err(ApiError::Validation(format!(
                        "field '{field_key}' elements must be strings"
                    )));
                };
                if !seen.insert(s) {
                    return Err(ApiError::Validation(format!(
                        "field '{field_key}' contains duplicate option '{s}'"
                    )));
                }
                if !active_option_set.contains(s) && !grandfathered_multi_keys.contains(s) {
                    return Err(ApiError::Validation(format!(
                        "field '{field_key}' has invalid or inactive option '{s}'"
                    )));
                }
            }
            Ok(())
        }
        FieldKind::Number => {
            let Some(n) = value.as_f64() else {
                return Err(ApiError::Validation(format!(
                    "field '{field_key}' must be a finite number"
                )));
            };
            if !n.is_finite() {
                return Err(ApiError::Validation(format!(
                    "field '{field_key}' must be a finite number"
                )));
            }
            Ok(())
        }
        FieldKind::Datetime => {
            let Some(raw) = value.as_str() else {
                return Err(ApiError::Validation(format!(
                    "field '{field_key}' must be an ISO-8601 date or timestamp string"
                )));
            };
            if is_valid_iso8601(raw) {
                Ok(())
            } else {
                Err(ApiError::Validation(format!(
                    "field '{field_key}' must be a valid ISO-8601 timestamp"
                )))
            }
        }
        FieldKind::Boolean => {
            if value.is_boolean() {
                Ok(())
            } else {
                Err(ApiError::Validation(format!(
                    "field '{field_key}' must be a boolean"
                )))
            }
        }
    }
}

fn title_case_key(key: &str) -> String {
    let title_cased: Vec<String> = key
        .split('_')
        .filter(|segment| !segment.is_empty())
        .map(|segment| {
            let mut chars = segment.chars();
            match chars.next() {
                Some(first) => format!("{}{}", first.to_uppercase(), chars.as_str()),
                None => String::new(),
            }
        })
        .collect();

    if title_cased.is_empty() {
        key.to_string()
    } else {
        title_cased.join(" ")
    }
}

fn is_value_present(kind: FieldKind, value: Option<&Value>) -> bool {
    let Some(val) = value else {
        return false;
    };
    if val.is_null() {
        return false;
    }
    match kind {
        FieldKind::Text | FieldKind::Textarea | FieldKind::Select | FieldKind::Datetime => {
            val.as_str().is_some_and(|s| !s.trim().is_empty())
        }
        FieldKind::MultiSelect => val.as_array().is_some_and(|arr| !arr.is_empty()),
        FieldKind::Number => val.as_f64().is_some_and(f64::is_finite),
        FieldKind::Boolean => val.is_boolean(),
    }
}

impl TicketSchemaSnapshot {
    /// Load all of a tenant's ticket field definitions and options from a connection pool ordered by `display_order ASC, id ASC`.
    pub async fn load(pool: &sqlx::PgPool, tenant_id: Uuid) -> Result<Self, ApiError> {
        let mut conn = pool.acquire().await?;
        Self::load_conn(&mut conn, tenant_id).await
    }

    /// Load all of a tenant's ticket field definitions and options inside an active database transaction.
    pub async fn load_tx(
        tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
        tenant_id: Uuid,
    ) -> Result<Self, ApiError> {
        Self::load_conn(tx, tenant_id).await
    }

    async fn load_conn(conn: &mut sqlx::PgConnection, tenant_id: Uuid) -> Result<Self, ApiError> {
        let definitions: Vec<FieldDefinitionRecord> = sqlx::query_as(
            "SELECT id, field_key, label, scope, field_kind, storage_kind, is_system,
                    is_required, default_value, placeholder, display_order,
                    requester_visible, is_active, created_at, updated_at
             FROM ticket_field_definitions
             WHERE tenant_id = $1
             ORDER BY scope ASC, display_order ASC, id ASC",
        )
        .bind(tenant_id)
        .fetch_all(&mut *conn)
        .await?;

        let options: Vec<FieldOptionRecord> = sqlx::query_as(
            "SELECT id, field_definition_id, option_key, label, description,
                    display_order, is_active, is_closed, is_initial, is_reopen_target,
                    created_at, updated_at
             FROM ticket_field_options
             WHERE tenant_id = $1
             ORDER BY display_order ASC, id ASC",
        )
        .bind(tenant_id)
        .fetch_all(&mut *conn)
        .await?;

        let mut options_by_field: HashMap<Uuid, Vec<FieldOptionRecord>> = HashMap::new();
        for opt in options {
            options_by_field
                .entry(opt.field_definition_id)
                .or_default()
                .push(opt);
        }

        let fields = definitions
            .into_iter()
            .map(|definition| {
                let opts = options_by_field.remove(&definition.id).unwrap_or_default();
                FieldWithOptions {
                    definition,
                    options: opts,
                }
            })
            .collect();

        Ok(Self { fields })
    }

    /// Construct a snapshot from pre-assembled field definitions with options.
    pub fn from_parts(fields: Vec<FieldWithOptions>) -> Self {
        Self { fields }
    }

    /// Return all field definitions and options in this snapshot.
    pub fn fields(&self) -> &[FieldWithOptions] {
        &self.fields
    }

    /// Return the portal-safe subset of fields (`priority`, `inquiry`/`request` `status`, and
    /// `requester_visible = true` detail fields for `global`, `inquiry`, and `request`).
    /// Includes inactive fields/options within this subset so historical tickets render accurately.
    pub fn portal_fields(&self) -> Vec<FieldWithOptions> {
        self.fields
            .iter()
            .filter(|f| match f.definition.storage_kind.as_str() {
                "priority" => true,
                "status" => matches!(f.definition.scope.as_str(), "inquiry" | "request"),
                "detail" => {
                    f.definition.requester_visible
                        && matches!(
                            f.definition.scope.as_str(),
                            "global" | "inquiry" | "request"
                        )
                }
                _ => false,
            })
            .cloned()
            .collect()
    }

    fn priority_field(&self) -> Option<&FieldWithOptions> {
        self.fields
            .iter()
            .find(|f| f.definition.storage_kind == "priority")
    }

    fn status_field(&self, ticket_type: TicketType) -> Option<&FieldWithOptions> {
        let scope = ticket_type.as_str();
        self.fields
            .iter()
            .find(|f| f.definition.storage_kind == "status" && f.definition.scope == scope)
    }

    fn detail_fields_for_type(&self, ticket_type: TicketType) -> Vec<&FieldWithOptions> {
        let scope = ticket_type.as_str();
        let mut out: Vec<&FieldWithOptions> = self
            .fields
            .iter()
            .filter(|f| {
                f.definition.storage_kind == "detail"
                    && (f.definition.scope == "global" || f.definition.scope == scope)
            })
            .collect();
        out.sort_by(|a, b| {
            let a_rank = i32::from(a.definition.scope != "global");
            let b_rank = i32::from(b.definition.scope != "global");
            a_rank
                .cmp(&b_rank)
                .then_with(|| a.definition.display_order.cmp(&b.definition.display_order))
                .then_with(|| a.definition.id.cmp(&b.definition.id))
        });
        out
    }

    /// Return the active default priority key (`priority.default_value` if active, else first active option).
    pub fn default_priority(&self) -> Result<&str, ApiError> {
        let field = self.priority_field().ok_or_else(|| {
            ApiError::Internal(anyhow::anyhow!("priority schema definition missing"))
        })?;
        if let Some(default_key) = field
            .definition
            .default_value
            .as_ref()
            .and_then(Value::as_str)
        {
            if field
                .options
                .iter()
                .any(|opt| opt.is_active && opt.option_key == default_key)
            {
                return Ok(default_key);
            }
        }
        field
            .options
            .iter()
            .find(|opt| opt.is_active)
            .map(|opt| opt.option_key.as_str())
            .ok_or_else(|| {
                ApiError::Internal(anyhow::anyhow!("no active priority options configured"))
            })
    }

    /// Return the active `is_initial = true` status key for `ticket_type`.
    pub fn default_initial_status(&self, ticket_type: TicketType) -> Result<&str, ApiError> {
        let field = self.status_field(ticket_type).ok_or_else(|| {
            ApiError::Internal(anyhow::anyhow!(
                "status schema definition missing for '{ticket_type}'"
            ))
        })?;
        field
            .options
            .iter()
            .find(|opt| opt.is_active && opt.is_initial)
            .or_else(|| {
                field
                    .options
                    .iter()
                    .find(|opt| opt.is_active && !opt.is_closed)
            })
            .map(|opt| opt.option_key.as_str())
            .ok_or_else(|| {
                ApiError::Internal(anyhow::anyhow!(
                    "no active initial status configured for '{ticket_type}'"
                ))
            })
    }

    /// Return the active `is_reopen_target = true` status key for `ticket_type`.
    pub fn reopen_target_status(&self, ticket_type: TicketType) -> Result<&str, ApiError> {
        let field = self.status_field(ticket_type).ok_or_else(|| {
            ApiError::Internal(anyhow::anyhow!(
                "status schema definition missing for '{ticket_type}'"
            ))
        })?;
        field
            .options
            .iter()
            .find(|opt| opt.is_active && opt.is_reopen_target)
            .or_else(|| {
                field
                    .options
                    .iter()
                    .find(|opt| opt.is_active && !opt.is_closed)
            })
            .map(|opt| opt.option_key.as_str())
            .ok_or_else(|| {
                ApiError::Internal(anyhow::anyhow!(
                    "no active reopen target status configured for '{ticket_type}'"
                ))
            })
    }

    /// Return the target closed status for portal cancellation (prefers active closed `cancelled`,
    /// falling back to the first active `is_closed = true` status).
    pub fn cancel_target_status(&self, ticket_type: TicketType) -> Result<&str, ApiError> {
        let field = self.status_field(ticket_type).ok_or_else(|| {
            ApiError::Internal(anyhow::anyhow!(
                "status schema definition missing for '{ticket_type}'"
            ))
        })?;
        field
            .options
            .iter()
            .find(|opt| opt.is_active && opt.is_closed && opt.option_key == "cancelled")
            .or_else(|| {
                field
                    .options
                    .iter()
                    .find(|opt| opt.is_active && opt.is_closed)
            })
            .map(|opt| opt.option_key.as_str())
            .ok_or_else(|| {
                ApiError::Internal(anyhow::anyhow!(
                    "no active closed status configured for '{ticket_type}'"
                ))
            })
    }

    /// Return whether `status` is configured as `is_closed = true` for `ticket_type` (active or inactive).
    pub fn is_closed_status(&self, ticket_type: TicketType, status: &str) -> bool {
        self.status_field(ticket_type)
            .and_then(|f| f.options.iter().find(|opt| opt.option_key == status))
            .is_some_and(|opt| opt.is_closed)
    }

    /// Resolve the human-readable label for `status_key` on `ticket_type`, falling back to a
    /// title-cased form of the snake_case key when no matching option is configured.
    pub fn status_label(&self, ticket_type: TicketType, status_key: &str) -> String {
        if let Some(opt) = self
            .status_field(ticket_type)
            .and_then(|f| f.options.iter().find(|opt| opt.option_key == status_key))
        {
            return opt.label.clone();
        }
        title_case_key(status_key)
    }

    /// Return the configured `display_order` for priority option `key`, where lower values indicate higher urgency.
    pub fn priority_display_order(&self, key: &str) -> Option<i32> {
        self.priority_field()
            .and_then(|f| f.options.iter().find(|opt| opt.option_key == key))
            .map(|opt| opt.display_order)
    }

    /// Resolve the human-readable label for priority option `key`, falling back to a
    /// title-cased form of the snake_case key when no matching option is configured.
    pub fn priority_label(&self, key: &str) -> String {
        if let Some(opt) = self
            .priority_field()
            .and_then(|f| f.options.iter().find(|opt| opt.option_key == key))
        {
            return opt.label.clone();
        }
        title_case_key(key)
    }

    /// Return whether `status` is the active `is_initial = true` status for `ticket_type`.
    pub fn is_initial_status(&self, ticket_type: TicketType, status: &str) -> bool {
        self.status_field(ticket_type)
            .and_then(|f| f.options.iter().find(|opt| opt.option_key == status))
            .is_some_and(|opt| opt.is_active && opt.is_initial)
    }

    /// Return whether `status` is an active open (`is_closed = false`) status for `ticket_type`.
    pub fn has_active_open_status(&self, ticket_type: TicketType, status: &str) -> bool {
        self.status_field(ticket_type)
            .and_then(|f| f.options.iter().find(|opt| opt.option_key == status))
            .is_some_and(|opt| opt.is_active && !opt.is_closed)
    }

    /// Return whether `priority` matches any known (active or inactive) priority option key.
    pub fn is_known_priority(&self, priority: &str) -> bool {
        self.priority_field()
            .is_some_and(|f| f.options.iter().any(|opt| opt.option_key == priority))
    }

    /// Return whether `field_key` is active for `ticket_type` and has active option `option_key`.
    pub fn has_active_detail_option(
        &self,
        ticket_type: TicketType,
        field_key: &str,
        option_key: &str,
    ) -> bool {
        self.active_detail_field(ticket_type, field_key)
            .is_some_and(|f| {
                f.options
                    .iter()
                    .any(|opt| opt.is_active && opt.option_key == option_key)
            })
    }

    /// Return all active options for the global `priority` field in display order.
    pub fn active_priority_options(&self) -> Vec<&FieldOptionRecord> {
        self.priority_field()
            .map(|f| f.options.iter().filter(|opt| opt.is_active).collect())
            .unwrap_or_default()
    }

    /// Return active `select` detail fields scoped to `global` or `ticket_type` with at least 2 active options.
    pub fn suggestable_select_detail_fields(
        &self,
        ticket_type: TicketType,
    ) -> Vec<&FieldWithOptions> {
        self.detail_fields_for_type(ticket_type)
            .into_iter()
            .filter(|f| {
                f.definition.is_active
                    && f.definition.field_kind == "select"
                    && f.options.iter().filter(|opt| opt.is_active).count() >= 2
            })
            .collect()
    }

    /// Return the set of active `detail` field keys scoped to `global` or `ticket_type`.
    pub fn active_detail_field_keys(&self, ticket_type: TicketType) -> HashSet<&str> {
        self.detail_fields_for_type(ticket_type)
            .into_iter()
            .filter(|f| f.definition.is_active)
            .map(|f| f.definition.field_key.as_str())
            .collect()
    }

    /// Return the active `detail` field `key` scoped to `global` or `ticket_type`.
    pub fn active_detail_field(
        &self,
        ticket_type: TicketType,
        key: &str,
    ) -> Option<&FieldWithOptions> {
        self.detail_fields_for_type(ticket_type)
            .into_iter()
            .find(|f| f.definition.is_active && f.definition.field_key == key)
    }

    /// Validate a ticket priority, grandfathering an unchanged inactive priority when `existing` matches.
    pub fn validate_priority(
        &self,
        priority: &str,
        existing: Option<&str>,
    ) -> Result<(), ApiError> {
        let field = self.priority_field().ok_or_else(|| {
            ApiError::Internal(anyhow::anyhow!("priority schema definition missing"))
        })?;
        let Some(opt) = field.options.iter().find(|o| o.option_key == priority) else {
            return Err(ApiError::Validation(format!(
                "invalid priority: {priority}"
            )));
        };
        if opt.is_active || existing == Some(priority) {
            Ok(())
        } else {
            Err(ApiError::Validation(format!(
                "priority '{priority}' is inactive and cannot be newly selected"
            )))
        }
    }

    /// Validate a ticket status for `ticket_type`, grandfathering an unchanged inactive status when `existing` matches.
    pub fn validate_status(
        &self,
        ticket_type: TicketType,
        status: &str,
        existing: Option<&str>,
    ) -> Result<(), ApiError> {
        let field = self.status_field(ticket_type).ok_or_else(|| {
            ApiError::Internal(anyhow::anyhow!(
                "status schema definition missing for '{ticket_type}'"
            ))
        })?;
        let Some(opt) = field.options.iter().find(|o| o.option_key == status) else {
            return Err(ApiError::Validation(format!(
                "invalid status '{status}' for ticket type '{ticket_type}'"
            )));
        };
        if opt.is_active || existing == Some(status) {
            Ok(())
        } else {
            Err(ApiError::Validation(format!(
                "status '{status}' is inactive for ticket type '{ticket_type}' and cannot be newly selected"
            )))
        }
    }

    /// Validate and normalize `tickets.details` on ticket creation across all 7 field kinds.
    pub fn normalize_and_validate_details_for_create(
        &self,
        ticket_type: TicketType,
        raw: &Map<String, Value>,
        requester_only: bool,
    ) -> Result<Map<String, Value>, ApiError> {
        let applicable = self.detail_fields_for_type(ticket_type);
        let by_key: HashMap<&str, &FieldWithOptions> = applicable
            .iter()
            .map(|f| (f.definition.field_key.as_str(), *f))
            .collect();

        let mut normalized = Map::new();

        for (key, value) in raw {
            let Some(field) = by_key.get(key.as_str()) else {
                return Err(ApiError::Validation(format!(
                    "invalid details for ticket type '{ticket_type}': unknown key '{key}'"
                )));
            };
            if requester_only {
                if !field.definition.requester_visible || !field.definition.is_active {
                    return Err(ApiError::Validation(format!(
                        "invalid details for ticket type '{ticket_type}': unknown key '{key}'"
                    )));
                }
            } else if !field.definition.is_active {
                return Err(ApiError::Validation(format!(
                    "invalid details for ticket type '{ticket_type}': field '{key}' is inactive"
                )));
            }
            if value.is_null() {
                continue;
            }
            let kind = FieldKind::parse(&field.definition.field_kind)?;
            let active_opts: Vec<&str> = field
                .options
                .iter()
                .filter(|o| o.is_active)
                .map(|o| o.option_key.as_str())
                .collect();
            validate_typed_value(
                key,
                kind,
                value,
                &active_opts,
                &HashSet::new(),
                field.definition.is_required,
            )?;
            normalized.insert(key.clone(), value.clone());
        }

        // Apply configured defaults for active applicable fields omitted (or null) in request
        for field in &applicable {
            if !field.definition.is_active {
                continue;
            }
            let key = &field.definition.field_key;
            if normalized.contains_key(key) {
                continue;
            }
            if let Some(default_val) = field.definition.default_value.as_ref() {
                if !default_val.is_null() {
                    let kind = FieldKind::parse(&field.definition.field_kind)?;
                    let active_opts: Vec<&str> = field
                        .options
                        .iter()
                        .filter(|o| o.is_active)
                        .map(|o| o.option_key.as_str())
                        .collect();
                    if validate_typed_value(
                        key,
                        kind,
                        default_val,
                        &active_opts,
                        &HashSet::new(),
                        false,
                    )
                    .is_ok()
                    {
                        normalized.insert(key.clone(), default_val.clone());
                    }
                }
            }
        }

        // Enforce is_required for active applicable fields (requester_visible only when requester_only)
        for field in &applicable {
            if !field.definition.is_active || !field.definition.is_required {
                continue;
            }
            if requester_only && !field.definition.requester_visible {
                continue;
            }
            let kind = FieldKind::parse(&field.definition.field_kind)?;
            if !is_value_present(kind, normalized.get(&field.definition.field_key)) {
                return Err(ApiError::Validation(format!(
                    "required detail field '{}' is missing",
                    field.definition.field_key
                )));
            }
        }

        validate_details_json_size(&normalized)?;
        Ok(normalized)
    }

    /// Validate `tickets.details` on ticket PATCH with grandfathering for untouched deactivated values/fields.
    pub fn validate_details_for_patch(
        &self,
        ticket_type: TicketType,
        existing: &Map<String, Value>,
        merged: &Map<String, Value>,
        touched_keys: &HashSet<String>,
    ) -> Result<(), ApiError> {
        let applicable = self.detail_fields_for_type(ticket_type);
        let by_key: HashMap<&str, &FieldWithOptions> = applicable
            .iter()
            .map(|f| (f.definition.field_key.as_str(), *f))
            .collect();

        for key in touched_keys {
            let existing_val = existing.get(key);
            let merged_val = merged.get(key);

            // Untouched key present in authoritative DB state is always grandfathered,
            // including legacy/unmapped keys that have no matching field definition.
            if existing_val.is_some() && existing_val == merged_val {
                continue;
            }

            let Some(field) = by_key.get(key.as_str()) else {
                return Err(ApiError::Validation(format!(
                    "invalid details for ticket type '{ticket_type}': unknown key '{key}'"
                )));
            };

            if existing_val == merged_val {
                continue;
            }

            if !field.definition.is_active {
                if merged_val.is_none_or(Value::is_null) {
                    continue;
                }
                return Err(ApiError::Validation(format!(
                    "invalid details for ticket type '{ticket_type}': field '{key}' is inactive and cannot be set"
                )));
            }

            let kind = FieldKind::parse(&field.definition.field_kind)?;
            let Some(next_val) = merged_val.filter(|v| !v.is_null()) else {
                if field.definition.is_required {
                    return Err(ApiError::Validation(format!(
                        "required detail field '{key}' cannot be cleared"
                    )));
                }
                continue;
            };

            let active_opts: Vec<&str> = field
                .options
                .iter()
                .filter(|o| o.is_active)
                .map(|o| o.option_key.as_str())
                .collect();

            let grandfathered_multi: HashSet<String> = if kind == FieldKind::MultiSelect {
                existing_val
                    .and_then(Value::as_array)
                    .map(|arr| {
                        arr.iter()
                            .filter_map(Value::as_str)
                            .map(ToString::to_string)
                            .collect()
                    })
                    .unwrap_or_default()
            } else {
                HashSet::new()
            };

            validate_typed_value(
                key,
                kind,
                next_val,
                &active_opts,
                &grandfathered_multi,
                field.definition.is_required,
            )?;
        }

        if !touched_keys.is_empty() {
            validate_details_json_size(merged)?;
        }

        Ok(())
    }

    /// Strip non-`requester_visible` detail keys from a ticket's `details` object for portal responses.
    pub fn filter_portal_details(&self, ticket_type: TicketType, details: &Value) -> Value {
        let Some(obj) = details.as_object() else {
            return Value::Object(Map::new());
        };
        let visible_keys: HashSet<&str> = self
            .detail_fields_for_type(ticket_type)
            .into_iter()
            .filter(|f| f.definition.requester_visible)
            .map(|f| f.definition.field_key.as_str())
            .collect();

        let filtered: Map<String, Value> = obj
            .iter()
            .filter(|(k, _)| visible_keys.contains(k.as_str()))
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        Value::Object(filtered)
    }

    /// Return `(label, readable value)` of the active requester-visible fields set in `details`,
    /// in display order.
    pub fn portal_detail_labels(
        &self,
        ticket_type: TicketType,
        details: &Value,
    ) -> Vec<(String, String)> {
        self.detail_fields_for_type(ticket_type)
            .into_iter()
            .filter(|f| f.definition.is_active && f.definition.requester_visible)
            .filter_map(|f| {
                let readable = |value: &Value| match value {
                    Value::String(raw) => f
                        .options
                        .iter()
                        .find(|opt| opt.option_key == *raw)
                        .map_or_else(|| raw.clone(), |opt| opt.label.clone()),
                    Value::Bool(true) => "Yes".to_string(),
                    Value::Bool(false) => "No".to_string(),
                    other => other.to_string(),
                };
                let text = match details.get(&f.definition.field_key)? {
                    Value::Null => return None,
                    Value::Array(items) => {
                        items.iter().map(readable).collect::<Vec<_>>().join(", ")
                    }
                    value => readable(value),
                };
                (!text.is_empty()).then(|| (f.definition.label.clone(), text))
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[allow(clippy::too_many_arguments)]
    fn make_opt(
        field_id: Uuid,
        key: &str,
        label: &str,
        order: i32,
        is_active: bool,
        is_closed: bool,
        is_initial: bool,
        is_reopen_target: bool,
    ) -> FieldOptionRecord {
        let now = Utc::now();
        FieldOptionRecord {
            id: Uuid::now_v7(),
            field_definition_id: field_id,
            option_key: key.to_string(),
            label: label.to_string(),
            description: Some(format!("Criteria for {key}")),
            display_order: order,
            is_active,
            is_closed,
            is_initial,
            is_reopen_target,
            created_at: now,
            updated_at: now,
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn make_field(
        key: &str,
        scope: &str,
        field_kind: &str,
        storage_kind: &str,
        is_system: bool,
        is_required: bool,
        default_value: Option<Value>,
        requester_visible: bool,
        is_active: bool,
        options: Vec<FieldOptionRecord>,
    ) -> FieldWithOptions {
        let now = Utc::now();
        let id = options
            .first()
            .map(|o| o.field_definition_id)
            .unwrap_or_else(Uuid::now_v7);
        FieldWithOptions {
            definition: FieldDefinitionRecord {
                id,
                field_key: key.to_string(),
                label: key.to_string(),
                scope: scope.to_string(),
                field_kind: field_kind.to_string(),
                storage_kind: storage_kind.to_string(),
                is_system,
                is_required,
                default_value,
                placeholder: None,
                display_order: 0,
                requester_visible,
                is_active,
                created_at: now,
                updated_at: now,
            },
            options,
        }
    }

    fn sample_snapshot() -> TicketSchemaSnapshot {
        let prio_id = Uuid::now_v7();
        let inc_status_id = Uuid::now_v7();
        let inq_status_id = Uuid::now_v7();
        let sev_id = Uuid::now_v7();
        let tags_id = Uuid::now_v7();

        TicketSchemaSnapshot::from_parts(vec![
            make_field(
                "priority",
                "global",
                "select",
                "priority",
                true,
                true,
                Some(json!("medium")),
                true,
                true,
                vec![
                    make_opt(prio_id, "urgent", "Urgent", 0, true, false, false, false),
                    make_opt(prio_id, "medium", "Medium", 1, true, false, false, false),
                    make_opt(
                        prio_id,
                        "legacy_p5",
                        "Legacy P5",
                        2,
                        false,
                        false,
                        false,
                        false,
                    ),
                ],
            ),
            make_field(
                "status",
                "incident",
                "select",
                "status",
                true,
                true,
                None,
                false,
                true,
                vec![
                    make_opt(inc_status_id, "new", "New", 0, true, false, true, false),
                    make_opt(
                        inc_status_id,
                        "in_progress",
                        "In Progress",
                        1,
                        true,
                        false,
                        false,
                        true,
                    ),
                    make_opt(
                        inc_status_id,
                        "old_open",
                        "Old Open",
                        2,
                        false,
                        false,
                        false,
                        false,
                    ),
                    make_opt(
                        inc_status_id,
                        "closed",
                        "Closed",
                        3,
                        true,
                        true,
                        false,
                        false,
                    ),
                    make_opt(
                        inc_status_id,
                        "old_closed",
                        "Old Closed",
                        4,
                        false,
                        true,
                        false,
                        false,
                    ),
                ],
            ),
            make_field(
                "status",
                "inquiry",
                "select",
                "status",
                true,
                true,
                None,
                true,
                true,
                vec![
                    make_opt(
                        inq_status_id,
                        "intake",
                        "Intake",
                        0,
                        true,
                        false,
                        true,
                        false,
                    ),
                    make_opt(
                        inq_status_id,
                        "working",
                        "Working",
                        1,
                        true,
                        false,
                        false,
                        true,
                    ),
                    make_opt(inq_status_id, "done", "Done", 2, true, true, false, false),
                    make_opt(
                        inq_status_id,
                        "cancelled",
                        "Cancelled",
                        3,
                        false,
                        true,
                        false,
                        false,
                    ),
                ],
            ),
            make_field(
                "severity",
                "incident",
                "select",
                "detail",
                false,
                false,
                None,
                false,
                true,
                vec![
                    make_opt(sev_id, "sev1", "Sev1", 0, true, false, false, false),
                    make_opt(sev_id, "sev2", "Sev2", 1, true, false, false, false),
                    make_opt(
                        sev_id, "sev0_old", "Sev0 Old", 2, false, false, false, false,
                    ),
                ],
            ),
            make_field(
                "tags",
                "global",
                "multi_select",
                "detail",
                false,
                false,
                None,
                true,
                true,
                vec![
                    make_opt(tags_id, "billing", "Billing", 0, true, false, false, false),
                    make_opt(
                        tags_id, "security", "Security", 1, true, false, false, false,
                    ),
                    make_opt(
                        tags_id,
                        "deprecated_tag",
                        "Deprecated",
                        2,
                        false,
                        false,
                        false,
                        false,
                    ),
                ],
            ),
            make_field(
                "sla_hours",
                "global",
                "number",
                "detail",
                false,
                false,
                None,
                true,
                true,
                vec![],
            ),
            make_field(
                "escalated",
                "global",
                "boolean",
                "detail",
                false,
                false,
                None,
                true,
                true,
                vec![],
            ),
            make_field(
                "due_at",
                "global",
                "datetime",
                "detail",
                false,
                false,
                None,
                true,
                true,
                vec![],
            ),
            make_field(
                "internal_note",
                "inquiry",
                "textarea",
                "detail",
                false,
                true,
                Some(json!("triage_pending")),
                false,
                true,
                vec![],
            ),
            make_field(
                "customer_ref",
                "inquiry",
                "text",
                "detail",
                false,
                true,
                None,
                true,
                true,
                vec![],
            ),
            make_field(
                "retired_field",
                "incident",
                "text",
                "detail",
                false,
                false,
                None,
                false,
                false,
                vec![],
            ),
        ])
    }

    #[test]
    fn validates_field_keys_and_option_keys() {
        assert!(validate_field_key("customer_tier").is_ok());
        assert!(validate_field_key("sla_hours_24").is_ok());
        for bad in [
            "",
            "Status",
            "status",
            "priority",
            "details",
            "id",
            "ticket_key",
            "1abc",
            "bad-hyphen",
            "has space",
            &"a".repeat(65),
        ] {
            assert!(
                validate_field_key(bad).is_err(),
                "expected invalid field key: {bad}"
            );
        }

        assert!(validate_option_key("sev1").is_ok());
        assert!(validate_option_key("p0_critical").is_ok());
        assert!(validate_option_key("tier-2").is_ok());
        for bad in [
            "",
            "Sev1",
            "_leading",
            "-leading",
            "bad space",
            &"a".repeat(65),
        ] {
            assert!(
                validate_option_key(bad).is_err(),
                "expected invalid option key: {bad}"
            );
        }
    }

    #[test]
    fn resolves_status_workflow_and_cancel_fallback() {
        let snap = sample_snapshot();
        assert_eq!(snap.default_priority().unwrap(), "medium");
        assert_eq!(
            snap.default_initial_status(TicketType::Incident).unwrap(),
            "new"
        );
        assert_eq!(
            snap.reopen_target_status(TicketType::Incident).unwrap(),
            "in_progress"
        );
        assert!(snap.is_closed_status(TicketType::Incident, "closed"));
        assert!(snap.is_closed_status(TicketType::Incident, "old_closed"));
        assert!(!snap.is_closed_status(TicketType::Incident, "new"));
        // Inquiry has `cancelled` inactive, so cancel_target_status falls back to first active closed (`done`).
        assert_eq!(
            snap.cancel_target_status(TicketType::Inquiry).unwrap(),
            "done"
        );
        assert!(snap.is_initial_status(TicketType::Inquiry, "intake"));
        assert!(!snap.is_initial_status(TicketType::Inquiry, "working"));
    }

    #[test]
    fn validates_all_seven_field_kinds_and_portal_scope_on_create() {
        let snap = sample_snapshot();

        // Portal create: requester_visible required `customer_ref` enforced, hidden `internal_note` default populated
        let raw = json!({
            "customer_ref": "ACME-42",
            "tags": ["billing", "security"],
            "sla_hours": 12.5,
            "escalated": false,
            "due_at": "2026-12-20T10:00:00Z"
        })
        .as_object()
        .unwrap()
        .clone();
        let normalized = snap
            .normalize_and_validate_details_for_create(TicketType::Inquiry, &raw, true)
            .unwrap();
        assert_eq!(normalized.get("customer_ref"), Some(&json!("ACME-42")));
        assert_eq!(
            normalized.get("internal_note"),
            Some(&json!("triage_pending"))
        );
        assert_eq!(normalized.get("escalated"), Some(&json!(false)));

        // Portal create rejects submitting hidden `internal_note` directly
        let hidden_submit = json!({
            "customer_ref": "ACME-42",
            "internal_note": "injected"
        })
        .as_object()
        .unwrap()
        .clone();
        assert!(snap
            .normalize_and_validate_details_for_create(TicketType::Inquiry, &hidden_submit, true)
            .is_err());

        // Rejects duplicate multi_select, inactive option, bad number, bad datetime, missing required
        let dup_tags = json!({ "customer_ref": "X", "tags": ["billing", "billing"] })
            .as_object()
            .unwrap()
            .clone();
        assert!(snap
            .normalize_and_validate_details_for_create(TicketType::Inquiry, &dup_tags, true)
            .is_err());

        let inactive_tag = json!({ "customer_ref": "X", "tags": ["deprecated_tag"] })
            .as_object()
            .unwrap()
            .clone();
        assert!(snap
            .normalize_and_validate_details_for_create(TicketType::Inquiry, &inactive_tag, true)
            .is_err());

        let bad_date = json!({ "customer_ref": "X", "due_at": "tomorrow" })
            .as_object()
            .unwrap()
            .clone();
        assert!(snap
            .normalize_and_validate_details_for_create(TicketType::Inquiry, &bad_date, true)
            .is_err());

        let missing_req = json!({}).as_object().unwrap().clone();
        assert!(snap
            .normalize_and_validate_details_for_create(TicketType::Inquiry, &missing_req, true)
            .is_err());
    }

    #[test]
    fn grandfathers_deactivated_values_and_untouched_required_fields_on_patch() {
        let snap = sample_snapshot();

        // Status & priority grandfathering
        assert!(snap
            .validate_priority("legacy_p5", Some("legacy_p5"))
            .is_ok());
        assert!(snap.validate_priority("legacy_p5", Some("medium")).is_err());
        assert!(snap
            .validate_status(TicketType::Incident, "old_open", Some("old_open"))
            .is_ok());
        assert!(snap
            .validate_status(TicketType::Incident, "old_open", Some("new"))
            .is_err());

        // Existing ticket holds inactive select option, inactive field, and deactivated multi_select item
        let existing = json!({
            "severity": "sev0_old",
            "retired_field": "legacy value",
            "tags": ["deprecated_tag", "billing"]
        })
        .as_object()
        .unwrap()
        .clone();

        // Untouched patch passes
        assert!(snap
            .validate_details_for_patch(TicketType::Incident, &existing, &existing, &HashSet::new())
            .is_ok());

        // Partial multi_select edit preserving existing deprecated_tag while switching billing -> security succeeds
        let mut merged_tags = existing.clone();
        merged_tags.insert("tags".to_string(), json!(["deprecated_tag", "security"]));
        let touched = HashSet::from(["tags".to_string()]);
        assert!(snap
            .validate_details_for_patch(TicketType::Incident, &existing, &merged_tags, &touched)
            .is_ok());

        // Clearing retired_field succeeds, but writing a new value to retired_field fails
        let mut cleared_retired = existing.clone();
        cleared_retired.remove("retired_field");
        assert!(snap
            .validate_details_for_patch(
                TicketType::Incident,
                &existing,
                &cleared_retired,
                &HashSet::from(["retired_field".to_string()])
            )
            .is_ok());

        let mut edited_retired = existing.clone();
        edited_retired.insert("retired_field".to_string(), json!("new val"));
        assert!(snap
            .validate_details_for_patch(
                TicketType::Incident,
                &existing,
                &edited_retired,
                &HashSet::from(["retired_field".to_string()])
            )
            .is_err());

        // Clearing an already-populated required field fails on PATCH
        let inq_existing = json!({ "customer_ref": "ACME-1" })
            .as_object()
            .unwrap()
            .clone();
        let inq_cleared = Map::new();
        assert!(snap
            .validate_details_for_patch(
                TicketType::Inquiry,
                &inq_existing,
                &inq_cleared,
                &HashSet::from(["customer_ref".to_string()])
            )
            .is_err());

        // Untouched missing required field on older inquiry ticket does not block unrelated edit
        let inq_empty = Map::new();
        assert!(snap
            .validate_details_for_patch(
                TicketType::Inquiry,
                &inq_empty,
                &inq_empty,
                &HashSet::new()
            )
            .is_ok());
    }

    #[test]
    fn grandfathers_untouched_unknown_legacy_keys_on_patch_but_rejects_new_or_mutated_unknown_keys()
    {
        let snap = sample_snapshot();
        let existing = json!({
            "severity": "sev2",
            "legacy_unmapped_key": "imported-value"
        })
        .as_object()
        .unwrap()
        .clone();

        // Full-object PowerSync PATCH sends every key including untouched legacy_unmapped_key
        let mut merged_other = existing.clone();
        merged_other.insert("severity".to_string(), json!("sev1"));
        let full_touched =
            HashSet::from(["severity".to_string(), "legacy_unmapped_key".to_string()]);
        assert!(
            snap.validate_details_for_patch(
                TicketType::Incident,
                &existing,
                &merged_other,
                &full_touched
            )
            .is_ok(),
            "untouched unknown legacy key must be grandfathered on PATCH"
        );

        // Mutating an existing unknown legacy key must fail
        let mut mutated_unknown = existing.clone();
        mutated_unknown.insert("legacy_unmapped_key".to_string(), json!("changed"));
        assert!(snap
            .validate_details_for_patch(
                TicketType::Incident,
                &existing,
                &mutated_unknown,
                &HashSet::from(["legacy_unmapped_key".to_string()])
            )
            .is_err());

        // Sending {"unknown_field": null} when the key did not exist in existing must still fail
        assert!(snap
            .validate_details_for_patch(
                TicketType::Incident,
                &existing,
                &existing,
                &HashSet::from(["unknown_field".to_string()])
            )
            .is_err());
    }

    #[test]
    fn filters_portal_details_to_requester_visible_fields_only() {
        let snap = sample_snapshot();
        let raw = json!({
            "customer_ref": "ACME-1",
            "tags": ["billing"],
            "internal_note": "secret triage info"
        });
        let filtered = snap.filter_portal_details(TicketType::Inquiry, &raw);
        assert_eq!(
            filtered,
            json!({
                "customer_ref": "ACME-1",
                "tags": ["billing"]
            })
        );
    }

    #[test]
    fn resolves_status_label_from_schema_or_falls_back_to_title_case() {
        let req_status_id = Uuid::now_v7();
        let snap = TicketSchemaSnapshot::from_parts(vec![make_field(
            "status",
            "request",
            "select",
            "status",
            true,
            true,
            None,
            true,
            true,
            vec![
                make_opt(req_status_id, "new", "New", 0, true, false, true, false),
                make_opt(
                    req_status_id,
                    "waiting_on_requester",
                    "Waiting on Requester",
                    1,
                    true,
                    false,
                    false,
                    false,
                ),
            ],
        )]);

        assert_eq!(
            snap.status_label(TicketType::Request, "waiting_on_requester"),
            "Waiting on Requester"
        );
        assert_eq!(
            snap.status_label(TicketType::Request, "custom_wait"),
            "Custom Wait"
        );
        assert_eq!(
            snap.status_label(TicketType::Incident, "custom_wait"),
            "Custom Wait"
        );
    }

    #[test]
    fn resolves_priority_display_order_and_label_with_title_case_fallback() {
        let priority_id = Uuid::now_v7();
        let snap = TicketSchemaSnapshot::from_parts(vec![make_field(
            "priority",
            "global",
            "select",
            "priority",
            true,
            true,
            Some(json!("medium")),
            true,
            true,
            vec![
                make_opt(
                    priority_id,
                    "urgent",
                    "Urgent",
                    0,
                    true,
                    false,
                    false,
                    false,
                ),
                make_opt(priority_id, "low", "Low", 3, true, false, false, false),
            ],
        )]);

        assert_eq!(snap.priority_display_order("urgent"), Some(0));
        assert_eq!(snap.priority_display_order("low"), Some(3));
        assert_eq!(snap.priority_display_order("unknown"), None);
        assert_eq!(snap.priority_label("urgent"), "Urgent");
        assert_eq!(snap.priority_label("super_high"), "Super High");
    }

    #[test]
    fn enforces_default_value_size_and_multi_select_limits() {
        // Text default value: 500 chars ok, 501 chars rejected
        let ok_text = json!("a".repeat(MAX_TEXT_DEFAULT_VALUE_CHARS));
        assert!(validate_default_value(FieldKind::Text, &ok_text, &[]).is_ok());
        let long_text = json!("a".repeat(MAX_TEXT_DEFAULT_VALUE_CHARS + 1));
        assert!(validate_default_value(FieldKind::Text, &long_text, &[]).is_err());

        // Textarea default value: 4000 ASCII chars (4002 JSON bytes <= 4096) ok, 4001 rejected
        let ok_textarea = json!("a".repeat(MAX_TEXTAREA_DEFAULT_VALUE_CHARS));
        assert!(validate_default_value(FieldKind::Textarea, &ok_textarea, &[]).is_ok());
        let long_textarea = json!("a".repeat(MAX_TEXTAREA_DEFAULT_VALUE_CHARS + 1));
        assert!(validate_default_value(FieldKind::Textarea, &long_textarea, &[]).is_err());

        // Multi-byte UTF-8 textarea within 4000 chars but > 4 KiB serialized JSON rejected
        let multibyte_textarea = json!("あ".repeat(1500)); // 4500 UTF-8 bytes > 4096
        assert!(validate_default_value(FieldKind::Textarea, &multibyte_textarea, &[]).is_err());

        // MultiSelect rejects > MAX_SCHEMA_OPTIONS_PER_FIELD items before iterating
        let option_keys: Vec<String> = (0..=MAX_SCHEMA_OPTIONS_PER_FIELD)
            .map(|i| format!("o{i}"))
            .collect();
        let option_refs: Vec<&str> = option_keys.iter().map(String::as_str).collect();
        let oversized_multi = Value::Array(
            option_keys
                .iter()
                .map(|k| Value::String(k.clone()))
                .collect(),
        );
        assert!(validate_typed_value(
            "tags",
            FieldKind::MultiSelect,
            &oversized_multi,
            &option_refs,
            &HashSet::new(),
            false,
        )
        .is_err());

        // Exactly MAX_SCHEMA_OPTIONS_PER_FIELD items succeeds in linear time
        let exact_multi = Value::Array(
            option_keys[..MAX_SCHEMA_OPTIONS_PER_FIELD]
                .iter()
                .map(|k| Value::String(k.clone()))
                .collect(),
        );
        assert!(validate_typed_value(
            "tags",
            FieldKind::MultiSelect,
            &exact_multi,
            &option_refs,
            &HashSet::new(),
            false,
        )
        .is_ok());
    }

    #[test]
    fn portal_create_returns_identical_unknown_key_error_for_missing_hidden_and_inactive_fields() {
        let mut fields = sample_snapshot().fields().to_vec();
        fields.push(make_field(
            "retired_portal_field",
            "inquiry",
            "text",
            "detail",
            false,
            false,
            None,
            true,
            false,
            vec![],
        ));
        let snap = TicketSchemaSnapshot::from_parts(fields);

        let err_msg = |key: &str, val: Value| -> String {
            let mut raw = Map::new();
            raw.insert("customer_ref".to_string(), json!("ACME-1"));
            raw.insert(key.to_string(), val);
            match snap.normalize_and_validate_details_for_create(TicketType::Inquiry, &raw, true) {
                Err(ApiError::Validation(msg)) => msg,
                other => panic!("expected Validation error for '{key}', got {other:?}"),
            }
        };

        for (key, val) in [
            ("nonexistent_key", json!("x")),
            ("internal_note", json!("x")),
            ("internal_note", Value::Null),
            ("retired_portal_field", json!("x")),
            ("retired_portal_field", Value::Null),
        ] {
            assert_eq!(
                err_msg(key, val),
                format!("invalid details for ticket type 'inquiry': unknown key '{key}'")
            );
        }
    }
}
