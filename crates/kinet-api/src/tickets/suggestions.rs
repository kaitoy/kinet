//! Decision API suggestion endpoint, PostgreSQL candidate pre-filtering, and threshold filtering.

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use axum::extract::{Path, State};
use axum::http::{header, HeaderValue};
use axum::response::IntoResponse;
use axum::Json;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::auth::OperatorUser;
use crate::decision::{resolve_choice_answer, DecisionAnswer, DecisionQuestion};
use crate::domain::{LinkType, TicketType};
use crate::error::{ApiError, ErrorResponse};
use crate::response::{ApiOk, ApiResponse};
use crate::schema::{FieldOptionRecord, TicketSchemaSnapshot};
use crate::AppState;

const MIN_FIELD_CONFIDENCE: f64 = 0.50;
const MIN_LINK_CONFIDENCE: f64 = 0.55;
const MAX_CANDIDATE_TICKETS: i64 = 8;
const MAX_CANDIDATE_SCAN_TICKETS: i64 = 500;
const MAX_LINKED_SUGGESTIONS: usize = 5;
const MAX_EXISTING_LINKED_IDS: usize = 200;
const MAX_TITLE_CHARS: usize = 500;
const MAX_DESCRIPTION_CHARS: usize = 4000;
const MAX_PG_TRGM_QUERY_CHARS: usize = 500;
const MAX_DETAIL_VALUE_CHARS: usize = 200;
const MAX_CANDIDATE_TITLE_CHARS: usize = 200;
const MAX_CANDIDATE_DESCRIPTION_CHARS: usize = 300;
const MAX_CANDIDATE_SERVICE_CHARS: usize = 100;
const MAX_SUGGESTION_DETAIL_FIELDS: usize = 20;
const MAX_SUGGESTION_OPTIONS_PER_FIELD: usize = 50;
const MAX_SUGGESTION_CRITERIA_CHARS: usize = 500;
const MAX_SUGGESTION_LABEL_CHARS: usize = 100;
const MAX_SUGGESTION_CONTEXT_CHARS: usize = 16_000;
const SUGGESTIONS_RATE_WINDOW: Duration = Duration::from_secs(60);
const RATE_LIMITER_PRUNE_THRESHOLD: usize = 256;

/// In-memory per-tenant sliding-window rate limiter for Decision API suggestion requests.
#[derive(Debug)]
pub struct SuggestionsRateLimiter {
    max_per_minute: usize,
    window: Duration,
    requests_by_tenant: Mutex<HashMap<Uuid, VecDeque<Instant>>>,
}

impl SuggestionsRateLimiter {
    /// Construct a new rate limiter permitting up to `max_per_minute` requests per tenant per 60 seconds.
    pub fn new(max_per_minute: usize) -> Self {
        Self {
            max_per_minute: max_per_minute.max(1),
            window: SUGGESTIONS_RATE_WINDOW,
            requests_by_tenant: Mutex::new(HashMap::new()),
        }
    }

    /// Record a request for `tenant_id` if within budget, or return the `Retry-After` delay in seconds.
    pub fn check_and_record(&self, tenant_id: Uuid) -> Result<(), u64> {
        self.check_and_record_at(tenant_id, Instant::now())
    }

    fn check_and_record_at(&self, tenant_id: Uuid, now: Instant) -> Result<(), u64> {
        let mut map = self
            .requests_by_tenant
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());

        if map.len() > RATE_LIMITER_PRUNE_THRESHOLD {
            map.retain(|_, timestamps| {
                while timestamps
                    .front()
                    .is_some_and(|&ts| now.saturating_duration_since(ts) >= self.window)
                {
                    timestamps.pop_front();
                }
                !timestamps.is_empty()
            });
        }

        let timestamps = map.entry(tenant_id).or_default();
        while timestamps
            .front()
            .is_some_and(|&ts| now.saturating_duration_since(ts) >= self.window)
        {
            timestamps.pop_front();
        }

        if timestamps.len() >= self.max_per_minute {
            let oldest = *timestamps.front().expect("non-empty when at or above cap");
            let elapsed = now.saturating_duration_since(oldest);
            let remaining = self.window.saturating_sub(elapsed);
            let retry_after_secs = remaining
                .as_millis()
                .saturating_add(999)
                .saturating_div(1000)
                .clamp(1, self.window.as_secs() as u128) as u64;
            return Err(retry_after_secs);
        }

        timestamps.push_back(now);
        Ok(())
    }
}

const PRIORITY_INSTRUCTIONS: &str = "Select the most appropriate ITSM ticket priority.";

const LINK_ALLOWED_OPTIONS: &[&str] = &[
    "none",
    "caused_by",
    "resolved_by",
    "included_in",
    "duplicates",
    "related_to",
];

fn default_empty_details() -> Value {
    Value::Object(serde_json::Map::new())
}

fn option_criteria_text(field_label: &str, opt: &FieldOptionRecord) -> String {
    let raw = if let Some(desc) = opt
        .description
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        desc.to_string()
    } else {
        format!(
            "Select '{}' ({}) for {}.",
            truncate_chars(&opt.label, MAX_SUGGESTION_LABEL_CHARS),
            opt.option_key,
            truncate_chars(field_label, MAX_SUGGESTION_LABEL_CHARS)
        )
    };
    truncate_chars(&raw, MAX_SUGGESTION_CRITERIA_CHARS)
}

/// Request payload for `POST /api/v1/tickets/{id}/suggestions`.
#[derive(Debug, Clone, Deserialize, ToSchema)]
pub struct TicketSuggestionsRequest {
    /// Ticket classification determining which type-specific detail fields are evaluated.
    pub ticket_type: TicketType,
    /// Current draft or persisted ticket title.
    pub title: String,
    /// Current draft or persisted ticket description.
    #[serde(default)]
    pub description: String,
    /// Current ticket priority key (suggestions matching this value are suppressed).
    #[serde(default)]
    pub priority: Option<String>,
    /// Current ticket `details` JSON object or `null` (defaults to `{}`).
    #[serde(default = "default_empty_details")]
    #[schema(value_type = Option<Object>)]
    pub details: Value,
    /// Ticket UUIDs already linked locally (excluded from candidate link suggestions).
    #[serde(default)]
    pub existing_linked_ticket_ids: Vec<Uuid>,
}

/// Suggested value and confidence for a single scalar field.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct FieldSuggestion {
    /// Suggested option value (e.g., `"urgent"`).
    pub value: String,
    /// Calibrated confidence score in `[0.0, 1.0]`.
    pub confidence: f64,
}

/// Suggested value and confidence for a type-specific `details` field.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct DetailFieldSuggestion {
    /// Field key inside `tickets.details` (e.g., `"severity"`).
    pub field: String,
    /// Suggested enum option value (e.g., `"sev1"`).
    pub value: String,
    /// Calibrated confidence score in `[0.0, 1.0]`.
    pub confidence: f64,
}

/// Suggested linked ticket candidate with proposed `LinkType` and confidence.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct LinkedTicketSuggestion {
    /// UUID of the suggested active candidate ticket.
    pub ticket_id: Uuid,
    /// Human-readable ticket key of the candidate (e.g., `"CHG-000018"`).
    pub ticket_key: String,
    /// Title of the candidate ticket.
    pub title: String,
    /// Ticket type classification of the candidate ticket.
    pub ticket_type: TicketType,
    /// Current workflow status of the candidate ticket.
    pub status: String,
    /// Suggested directed link relationship from the current ticket to this candidate.
    pub link_type: LinkType,
    /// Calibrated confidence score in `[0.0, 1.0]`.
    pub confidence: f64,
}

/// Response returned by `POST /api/v1/tickets/{id}/suggestions`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct TicketSuggestionsResponse {
    /// Whether Decision API suggestions are enabled on the server.
    pub enabled: bool,
    /// Suggested priority if above threshold and distinct from current priority.
    pub priority: Option<FieldSuggestion>,
    /// Suggested values for applicable type-specific enum fields.
    pub detail_fields: Vec<DetailFieldSuggestion>,
    /// Up to 5 suggested linked tickets ordered by confidence descending then key ascending.
    pub linked_tickets: Vec<LinkedTicketSuggestion>,
}

impl TicketSuggestionsResponse {
    fn empty(enabled: bool) -> Self {
        Self {
            enabled,
            priority: None,
            detail_fields: Vec::new(),
            linked_tickets: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, sqlx::FromRow)]
struct CandidateTicket {
    id: Uuid,
    ticket_key: String,
    ticket_type: String,
    title: String,
    description: String,
    status: String,
    priority: String,
    affected_service: Option<String>,
    updated_at: DateTime<Utc>,
}

/// Format `timestamp` relative to `now` into a compact human-readable label.
pub fn format_relative_time(timestamp: DateTime<Utc>, now: DateTime<Utc>) -> String {
    let secs = (now - timestamp).num_seconds();
    if secs < 60 {
        "just now".to_string()
    } else if secs < 3_600 {
        format!("{}m ago", secs / 60)
    } else if secs < 86_400 {
        format!("{}h ago", secs / 3_600)
    } else if secs < 30 * 86_400 {
        format!("{}d ago", secs / 86_400)
    } else {
        let months = (secs / (30 * 86_400)).max(1);
        format!("{months}mo ago")
    }
}

fn truncate_chars(raw: &str, max_chars: usize) -> String {
    let total = raw.chars().count();
    if total <= max_chars {
        return raw.to_string();
    }
    if max_chars <= 3 {
        return raw.chars().take(max_chars).collect();
    }
    let mut out: String = raw.chars().take(max_chars - 3).collect();
    out.push_str("...");
    out
}

fn normalize_single_line(raw: &str, max_chars: usize) -> String {
    let collapsed = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    truncate_chars(&collapsed, max_chars)
}

fn normalize_existing_linked_ids(ids: &[Uuid]) -> Vec<Uuid> {
    let mut seen = HashSet::with_capacity(ids.len().min(MAX_EXISTING_LINKED_IDS));
    let mut deduped = Vec::with_capacity(ids.len().min(MAX_EXISTING_LINKED_IDS));
    for &id in ids {
        if seen.insert(id) {
            deduped.push(id);
            if deduped.len() >= MAX_EXISTING_LINKED_IDS {
                break;
            }
        }
    }
    deduped
}

fn build_suggestion_questions(
    schema: &TicketSchemaSnapshot,
    ticket_type: TicketType,
    candidates: &[CandidateTicket],
) -> BTreeMap<String, DecisionQuestion> {
    let mut questions = BTreeMap::new();

    let active_priorities = schema.active_priority_options();
    if active_priorities.len() >= 2 {
        let criteria: BTreeMap<String, String> = active_priorities
            .iter()
            .take(MAX_SUGGESTION_OPTIONS_PER_FIELD)
            .map(|opt| {
                (
                    opt.option_key.clone(),
                    option_criteria_text("Priority", opt),
                )
            })
            .collect();
        questions.insert(
            "priority".to_string(),
            DecisionQuestion::Choice {
                instructions: PRIORITY_INSTRUCTIONS.to_string(),
                criteria,
            },
        );
    }

    for detail_field in schema
        .suggestable_select_detail_fields(ticket_type)
        .into_iter()
        .take(MAX_SUGGESTION_DETAIL_FIELDS)
    {
        let criteria: BTreeMap<String, String> = detail_field
            .options
            .iter()
            .filter(|opt| opt.is_active)
            .take(MAX_SUGGESTION_OPTIONS_PER_FIELD)
            .map(|opt| {
                (
                    opt.option_key.clone(),
                    option_criteria_text(&detail_field.definition.label, opt),
                )
            })
            .collect();
        if criteria.len() < 2 {
            continue;
        }
        let label = truncate_chars(&detail_field.definition.label, MAX_SUGGESTION_LABEL_CHARS);
        questions.insert(
            format!("detail__{}", detail_field.definition.field_key),
            DecisionQuestion::Choice {
                instructions: truncate_chars(
                    &format!(
                        "Select the most appropriate '{label}' value for this {} ticket.",
                        ticket_type.as_str()
                    ),
                    MAX_SUGGESTION_CRITERIA_CHARS,
                ),
                criteria,
            },
        );
    }

    for (idx, candidate) in candidates.iter().enumerate() {
        let mut criteria = BTreeMap::new();
        criteria.insert(
            "none".to_string(),
            "No meaningful operational or causal relationship to this candidate ticket."
                .to_string(),
        );
        criteria.insert(
            "caused_by".to_string(),
            format!("The Current Ticket was caused or triggered by candidate [C{idx}]."),
        );
        criteria.insert(
            "resolved_by".to_string(),
            format!("The Current Ticket is resolved or fixed by candidate [C{idx}]."),
        );
        criteria.insert(
            "included_in".to_string(),
            format!("The Current Ticket is included in or part of candidate [C{idx}]."),
        );
        criteria.insert(
            "duplicates".to_string(),
            format!("The Current Ticket reports the same underlying issue as candidate [C{idx}]."),
        );
        criteria.insert(
            "related_to".to_string(),
            format!(
                "The Current Ticket shares service, context, or dependency with candidate [C{idx}]."
            ),
        );

        questions.insert(
            format!("link__{idx}"),
            DecisionQuestion::Choice {
                instructions: format!(
                    "Classify the directed relationship from the Current Ticket to [C{idx}] ({}, {}). Choose 'none' if no meaningful link exists.",
                    candidate.ticket_key, candidate.ticket_type
                ),
                criteria,
            },
        );
    }

    questions
}

fn format_suggestion_context(
    schema: &TicketSchemaSnapshot,
    req: &TicketSuggestionsRequest,
    candidates: &[CandidateTicket],
    now: DateTime<Utc>,
) -> String {
    let mut out = String::new();
    out.push_str("Current Ticket:\n");
    out.push_str(&format!("- Type: {}\n", req.ticket_type.as_str()));

    let title = normalize_single_line(&req.title, MAX_TITLE_CHARS);
    if !title.is_empty() {
        out.push_str(&format!("- Title: {title}\n"));
    }

    let description = truncate_chars(req.description.trim(), MAX_DESCRIPTION_CHARS);
    if !description.is_empty() {
        out.push_str(&format!("- Description: {description}\n"));
    }

    let allowed_detail_keys = schema.active_detail_field_keys(req.ticket_type);
    if let Some(details_obj) = req.details.as_object() {
        let mut pairs: Vec<(&str, String)> = details_obj
            .iter()
            .filter(|(key, _)| allowed_detail_keys.contains(key.as_str()))
            .filter_map(|(key, val)| match val {
                Value::Null => None,
                Value::String(s) => {
                    let clean = normalize_single_line(s, MAX_DETAIL_VALUE_CHARS);
                    if clean.is_empty() {
                        None
                    } else {
                        Some((key.as_str(), clean))
                    }
                }
                Value::Number(_) | Value::Bool(_) => Some((key.as_str(), val.to_string())),
                Value::Array(items) => {
                    let joined: Vec<&str> = items.iter().filter_map(Value::as_str).collect();
                    if joined.is_empty() {
                        None
                    } else {
                        Some((
                            key.as_str(),
                            normalize_single_line(&joined.join("|"), MAX_DETAIL_VALUE_CHARS),
                        ))
                    }
                }
                _ => None,
            })
            .collect();
        pairs.sort_by(|a, b| a.0.cmp(b.0));

        if !pairs.is_empty() {
            let formatted_pairs: Vec<String> =
                pairs.into_iter().map(|(k, v)| format!("{k}={v}")).collect();
            out.push_str(&format!("- Details: {}\n", formatted_pairs.join(", ")));
        }
    }

    if !candidates.is_empty() {
        out.push_str("\nCandidate Active Tickets (for potential linking):\n");
        for (idx, cand) in candidates.iter().enumerate() {
            let rel_time = format_relative_time(cand.updated_at, now);
            let service_part = cand
                .affected_service
                .as_deref()
                .map(|svc| normalize_single_line(svc, MAX_CANDIDATE_SERVICE_CHARS))
                .filter(|svc| !svc.is_empty())
                .map(|svc| format!(", service: {svc}"))
                .unwrap_or_default();
            let cand_title = normalize_single_line(&cand.title, MAX_CANDIDATE_TITLE_CHARS);
            let cand_desc =
                normalize_single_line(&cand.description, MAX_CANDIDATE_DESCRIPTION_CHARS);
            let desc_part = if cand_desc.is_empty() {
                String::new()
            } else {
                format!(" — {cand_desc}")
            };

            out.push_str(&format!(
                "[C{idx}] {} ({}, status: {}, priority: {}, updated {}{}): {}{}\n",
                cand.ticket_key,
                cand.ticket_type,
                cand.status,
                cand.priority,
                rel_time,
                service_part,
                cand_title,
                desc_part
            ));
        }
    }

    truncate_chars(&out, MAX_SUGGESTION_CONTEXT_CHARS)
}

fn filter_and_build_response(
    schema: &TicketSchemaSnapshot,
    req: &TicketSuggestionsRequest,
    candidates: &[CandidateTicket],
    answers: &BTreeMap<String, DecisionAnswer>,
) -> TicketSuggestionsResponse {
    let active_priority_keys: Vec<&str> = schema
        .active_priority_options()
        .into_iter()
        .take(MAX_SUGGESTION_OPTIONS_PER_FIELD)
        .map(|opt| opt.option_key.as_str())
        .collect();
    let current_priority = req
        .priority
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());

    let priority = if active_priority_keys.len() >= 2 {
        answers
            .get("priority")
            .and_then(|ans| resolve_choice_answer(ans, &active_priority_keys))
            .filter(|res| res.confidence >= MIN_FIELD_CONFIDENCE)
            .filter(|res| current_priority.is_none_or(|current| current != res.value))
            .map(|res| FieldSuggestion {
                value: res.value,
                confidence: res.confidence,
            })
    } else {
        None
    };

    let mut detail_fields = Vec::new();
    for detail_field in schema
        .suggestable_select_detail_fields(req.ticket_type)
        .into_iter()
        .take(MAX_SUGGESTION_DETAIL_FIELDS)
    {
        let field_key = detail_field.definition.field_key.as_str();
        let q_key = format!("detail__{field_key}");
        let Some(ans) = answers.get(&q_key) else {
            continue;
        };
        let allowed: Vec<&str> = detail_field
            .options
            .iter()
            .filter(|opt| opt.is_active)
            .take(MAX_SUGGESTION_OPTIONS_PER_FIELD)
            .map(|opt| opt.option_key.as_str())
            .collect();
        let Some(res) = resolve_choice_answer(ans, &allowed) else {
            continue;
        };
        if res.confidence < MIN_FIELD_CONFIDENCE {
            continue;
        }
        let current_val = req
            .details
            .get(field_key)
            .and_then(Value::as_str)
            .map(str::trim);
        if current_val == Some(res.value.as_str()) {
            continue;
        }

        detail_fields.push(DetailFieldSuggestion {
            field: field_key.to_string(),
            value: res.value,
            confidence: res.confidence,
        });
    }

    let mut linked_tickets = Vec::new();
    for (idx, cand) in candidates.iter().enumerate() {
        let q_key = format!("link__{idx}");
        let Some(ans) = answers.get(&q_key) else {
            continue;
        };
        let Some(res) = resolve_choice_answer(ans, LINK_ALLOWED_OPTIONS) else {
            continue;
        };
        if res.value == "none" || res.confidence < MIN_LINK_CONFIDENCE {
            continue;
        }
        let Ok(link_type) = LinkType::parse(&res.value) else {
            continue;
        };
        let Ok(ticket_type) = TicketType::parse(&cand.ticket_type) else {
            continue;
        };

        linked_tickets.push(LinkedTicketSuggestion {
            ticket_id: cand.id,
            ticket_key: cand.ticket_key.clone(),
            title: cand.title.clone(),
            ticket_type,
            status: cand.status.clone(),
            link_type,
            confidence: res.confidence,
        });
    }

    linked_tickets.sort_by(|a, b| {
        b.confidence
            .total_cmp(&a.confidence)
            .then_with(|| a.ticket_key.cmp(&b.ticket_key))
    });
    linked_tickets.truncate(MAX_LINKED_SUGGESTIONS);

    TicketSuggestionsResponse {
        enabled: true,
        priority,
        detail_fields,
        linked_tickets,
    }
}

/// Evaluate priority, type-specific enum fields, and candidate ticket links via the Decision API.
#[utoipa::path(
    post,
    path = "/api/v1/tickets/{id}/suggestions",
    operation_id = "tickets_suggest",
    tag = "tickets",
    security(("bearer_auth" = [])),
    params(
        ("id" = Uuid, Path, description = "Ticket UUID")
    ),
    request_body = TicketSuggestionsRequest,
    responses(
        (status = 200, description = "Ticket field and link suggestions (or disabled indicator)", body = ApiResponse<TicketSuggestionsResponse>),
        (status = 400, description = "Invalid request payload", body = ErrorResponse),
        (status = 401, description = "Unauthorized", body = ErrorResponse),
        (status = 403, description = "Operator role required", body = ErrorResponse),
        (status = 404, description = "Ticket not found", body = ErrorResponse),
        (status = 429, description = "Suggestions rate limit exceeded", body = ErrorResponse),
        (status = 502, description = "Decision API upstream failure", body = ErrorResponse),
        (status = 504, description = "Decision API request timed out", body = ErrorResponse),
    )
)]
pub async fn suggest_ticket_fields(
    State(state): State<AppState>,
    OperatorUser(operator): OperatorUser,
    Path(ticket_id): Path<Uuid>,
    Json(req): Json<TicketSuggestionsRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let ticket_exists: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM tickets WHERE id = $1 AND tenant_id = $2)",
    )
    .bind(ticket_id)
    .bind(operator.tenant_id)
    .fetch_one(&state.pool)
    .await?;
    if !ticket_exists {
        return Err(ApiError::NotFound);
    }

    let Some(decision_client) = state.decision.as_ref() else {
        return Ok(ApiOk(TicketSuggestionsResponse::empty(false)).into_response());
    };

    let details_obj = match &req.details {
        Value::Object(map) => Some(map),
        Value::Null => None,
        _ => {
            return Err(ApiError::Validation(
                "details must be a JSON object or null".to_string(),
            ));
        }
    };

    let trimmed_title = req.title.trim();
    let trimmed_desc = req.description.trim();
    if trimmed_title.is_empty() && trimmed_desc.is_empty() {
        return Ok(ApiOk(TicketSuggestionsResponse::empty(true)).into_response());
    }

    if let Err(retry_after_secs) = state
        .suggestions_rate_limiter
        .check_and_record(operator.tenant_id)
    {
        let mut resp = ApiError::TooManyRequests(format!(
            "Suggestions rate limit exceeded; retry after {retry_after_secs} seconds"
        ))
        .into_response();
        if let Ok(val) = HeaderValue::from_str(&retry_after_secs.to_string()) {
            resp.headers_mut().insert(header::RETRY_AFTER, val);
        }
        return Ok(resp);
    }

    let excluded_ids = normalize_existing_linked_ids(&req.existing_linked_ticket_ids);
    let affected_service = details_obj
        .and_then(|map| map.get("affected_service"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_lowercase);

    let raw_query = match (trimmed_title.is_empty(), trimmed_desc.is_empty()) {
        (false, false) => format!("{trimmed_title} {trimmed_desc}"),
        (false, true) => trimmed_title.to_string(),
        (true, false) => trimmed_desc.to_string(),
        (true, true) => unreachable!("empty title and description handled above"),
    };
    let similarity_query = truncate_chars(&raw_query, MAX_PG_TRGM_QUERY_CHARS);

    let candidates: Vec<CandidateTicket> = sqlx::query_as(
        "WITH recent_candidates AS (
             SELECT
                 t.id,
                 t.ticket_key,
                 t.ticket_type,
                 t.title,
                 left(t.description, 2000) AS description_prefix,
                 t.status,
                 t.priority,
                 t.details->>'affected_service' AS affected_service,
                 t.updated_at
             FROM tickets t
             WHERE t.tenant_id = $6
               AND t.is_archived = FALSE
               AND t.id <> $1
               AND NOT EXISTS (
                   SELECT 1
                   FROM ticket_links l
                   WHERE (l.source_ticket_id = $1 AND l.target_ticket_id = t.id)
                      OR (l.target_ticket_id = $1 AND l.source_ticket_id = t.id)
               )
               AND NOT (t.id = ANY($2))
             ORDER BY t.updated_at DESC, t.id DESC
             LIMIT $7
         )
         SELECT
             c.id,
             c.ticket_key,
             c.ticket_type,
             c.title,
             left(c.description_prefix, 300) AS description,
             c.status,
             c.priority,
             c.affected_service,
             c.updated_at
         FROM recent_candidates c
         ORDER BY (
             CASE
                 WHEN $3::text IS NOT NULL
                      AND lower(trim(COALESCE(c.affected_service, ''))) = $3
                 THEN 1.0::double precision
                 ELSE 0.0::double precision
             END
             + GREATEST(similarity(c.title, $4), similarity(c.description_prefix, $4))::double precision
         ) DESC,
         c.updated_at DESC,
         c.id DESC
         LIMIT $5",
    )
    .bind(ticket_id)
    .bind(&excluded_ids)
    .bind(affected_service.as_deref())
    .bind(&similarity_query)
    .bind(MAX_CANDIDATE_TICKETS)
    .bind(operator.tenant_id)
    .bind(MAX_CANDIDATE_SCAN_TICKETS)
    .fetch_all(&state.pool)
    .await?;

    let schema = TicketSchemaSnapshot::load(&state.pool, operator.tenant_id).await?;
    let context = format_suggestion_context(&schema, &req, &candidates, Utc::now());
    let questions = build_suggestion_questions(&schema, req.ticket_type, &candidates);
    let answers = decision_client.evaluate(&context, &questions).await?;

    let response = filter_and_build_response(&schema, &req, &candidates, &answers);
    Ok(ApiOk(response).into_response())
}

#[cfg(test)]
mod tests {
    use chrono::Duration;
    use serde_json::json;

    use super::*;

    fn make_candidate(
        ticket_key: &str,
        ticket_type: &str,
        title: &str,
        now: DateTime<Utc>,
    ) -> CandidateTicket {
        CandidateTicket {
            id: Uuid::now_v7(),
            ticket_key: ticket_key.to_string(),
            ticket_type: ticket_type.to_string(),
            title: title.to_string(),
            description: "Candidate description".to_string(),
            status: "in_progress".to_string(),
            priority: "high".to_string(),
            affected_service: Some("payments".to_string()),
            updated_at: now - Duration::minutes(15),
        }
    }

    fn choice_answer(choice: &str, confidence: f64) -> DecisionAnswer {
        let mut probs = BTreeMap::new();
        probs.insert(choice.to_string(), confidence);
        DecisionAnswer {
            answer_type: Some("choice".to_string()),
            choice: Some(choice.to_string()),
            probabilities: Some(probs),
            ..Default::default()
        }
    }

    #[test]
    fn formats_relative_timestamps_cleanly() {
        let now = Utc::now();
        assert_eq!(format_relative_time(now, now), "just now");
        assert_eq!(
            format_relative_time(now - Duration::seconds(45), now),
            "just now"
        );
        assert_eq!(
            format_relative_time(now - Duration::minutes(15), now),
            "15m ago"
        );
        assert_eq!(
            format_relative_time(now - Duration::hours(3), now),
            "3h ago"
        );
        assert_eq!(format_relative_time(now - Duration::days(4), now), "4d ago");
        assert_eq!(
            format_relative_time(now - Duration::days(65), now),
            "2mo ago"
        );
        assert_eq!(
            format_relative_time(now + Duration::seconds(120), now),
            "just now"
        );
    }

    fn sample_schema() -> TicketSchemaSnapshot {
        use crate::schema::{FieldDefinitionRecord, FieldWithOptions};
        let now = Utc::now();
        let make_text = |scope: &str, key: &str, label: &str, is_active: bool| FieldWithOptions {
            definition: FieldDefinitionRecord {
                id: Uuid::now_v7(),
                field_key: key.to_string(),
                label: label.to_string(),
                scope: scope.to_string(),
                field_kind: "text".to_string(),
                storage_kind: "detail".to_string(),
                is_system: false,
                is_required: false,
                default_value: None,
                placeholder: None,
                display_order: 0,
                requester_visible: false,
                is_active,
                created_at: now,
                updated_at: now,
            },
            options: Vec::new(),
        };
        let make_select = |scope: &str,
                           key: &str,
                           label: &str,
                           storage_kind: &str,
                           opts: &[(&str, &str, Option<&str>)]| {
            let fid = Uuid::now_v7();
            FieldWithOptions {
                definition: FieldDefinitionRecord {
                    id: fid,
                    field_key: key.to_string(),
                    label: label.to_string(),
                    scope: scope.to_string(),
                    field_kind: "select".to_string(),
                    storage_kind: storage_kind.to_string(),
                    is_system: storage_kind != "detail",
                    is_required: storage_kind != "detail",
                    default_value: None,
                    placeholder: None,
                    display_order: 0,
                    requester_visible: false,
                    is_active: true,
                    created_at: now,
                    updated_at: now,
                },
                options: opts
                    .iter()
                    .enumerate()
                    .map(|(i, (ok, ol, desc))| FieldOptionRecord {
                        id: Uuid::now_v7(),
                        field_definition_id: fid,
                        option_key: (*ok).to_string(),
                        label: (*ol).to_string(),
                        description: desc.map(ToString::to_string),
                        display_order: i as i32,
                        is_active: true,
                        is_closed: false,
                        is_initial: false,
                        is_reopen_target: false,
                        created_at: now,
                        updated_at: now,
                    })
                    .collect(),
            }
        };

        TicketSchemaSnapshot::from_parts(vec![
            make_select(
                "global",
                "priority",
                "Priority",
                "priority",
                &[
                    ("urgent", "Urgent", Some("Critical outage")),
                    ("high", "High", Some("Major degradation")),
                    ("medium", "Medium", Some("Standard issue")),
                    ("low", "Low", None),
                ],
            ),
            make_select(
                "incident",
                "severity",
                "Severity",
                "detail",
                &[
                    ("sev1", "Sev1", Some("Critical")),
                    ("sev2", "Sev2", Some("Major")),
                    ("sev3", "Sev3", Some("Moderate")),
                    ("sev4", "Sev4", Some("Minor")),
                ],
            ),
            make_text("incident", "impact", "Impact", true),
            make_text("incident", "affected_service", "Affected Service", true),
            make_text("incident", "retired_note", "Retired Note", false),
            make_select(
                "change_request",
                "change_type",
                "Change Type",
                "detail",
                &[
                    ("standard", "Standard", Some("Routine")),
                    ("normal", "Normal", Some("Standard review")),
                    ("emergency", "Emergency", Some("Urgent")),
                ],
            ),
            make_select(
                "change_request",
                "risk_level",
                "Risk Level",
                "detail",
                &[
                    ("low", "Low", Some("Low risk")),
                    ("medium", "Medium", Some("Medium risk")),
                    ("high", "High", Some("High risk")),
                ],
            ),
            make_select(
                "inquiry",
                "channel",
                "Channel",
                "detail",
                &[
                    ("portal", "Portal", Some("Portal")),
                    ("email", "Email", Some("Email")),
                    ("chat", "Chat", Some("Chat")),
                    ("phone", "Phone", Some("Phone")),
                ],
            ),
        ])
    }

    #[test]
    fn builds_expected_questions_per_ticket_type() {
        let now = Utc::now();
        let schema = sample_schema();
        let candidates = vec![
            make_candidate("INC-000041", "incident", "Payment gateway pool", now),
            make_candidate("CHG-000018", "change_request", "Upgrade TLS proxy", now),
        ];

        let incident_qs = build_suggestion_questions(&schema, TicketType::Incident, &candidates);
        assert_eq!(
            incident_qs.keys().cloned().collect::<Vec<_>>(),
            vec!["detail__severity", "link__0", "link__1", "priority"]
        );
        match &incident_qs["priority"] {
            DecisionQuestion::Choice { criteria, .. } => {
                assert_eq!(criteria["low"], "Select 'Low' (low) for Priority.");
            }
            other => panic!("expected Choice for priority, got {other:?}"),
        }
        match &incident_qs["detail__severity"] {
            DecisionQuestion::Choice { criteria, .. } => {
                assert_eq!(
                    criteria.keys().cloned().collect::<Vec<_>>(),
                    vec!["sev1", "sev2", "sev3", "sev4"]
                );
            }
            other => panic!("expected Choice for detail__severity, got {other:?}"),
        }
        match &incident_qs["link__0"] {
            DecisionQuestion::Choice { criteria, .. } => {
                assert_eq!(
                    criteria.keys().cloned().collect::<Vec<_>>(),
                    vec![
                        "caused_by",
                        "duplicates",
                        "included_in",
                        "none",
                        "related_to",
                        "resolved_by",
                    ]
                );
            }
            other => panic!("expected Choice for link__0, got {other:?}"),
        }

        let change_qs = build_suggestion_questions(&schema, TicketType::ChangeRequest, &[]);
        assert_eq!(
            change_qs.keys().cloned().collect::<Vec<_>>(),
            vec!["detail__change_type", "detail__risk_level", "priority"]
        );

        let inquiry_qs = build_suggestion_questions(&schema, TicketType::Inquiry, &[]);
        assert_eq!(
            inquiry_qs.keys().cloned().collect::<Vec<_>>(),
            vec!["detail__channel", "priority"]
        );

        for tt in [
            TicketType::Problem,
            TicketType::Release,
            TicketType::Request,
        ] {
            assert!(schema.suggestable_select_detail_fields(tt).is_empty());
            let qs = build_suggestion_questions(&schema, tt, &candidates);
            assert_eq!(
                qs.keys().cloned().collect::<Vec<_>>(),
                vec!["link__0", "link__1", "priority"]
            );
        }
    }

    #[test]
    fn filters_thresholds_matching_values_and_caps_links() {
        let now = Utc::now();
        let schema = sample_schema();
        let candidates = vec![
            make_candidate("INC-000010", "incident", "Cand 0", now),
            make_candidate("CHG-000020", "change_request", "Cand 1", now),
            make_candidate("INC-000030", "incident", "Cand 2", now),
            make_candidate("PRB-000040", "problem", "Cand 3", now),
            make_candidate("REL-000050", "release", "Cand 4", now),
            make_candidate("REQ-000060", "request", "Cand 5", now),
            make_candidate("INC-000070", "incident", "Cand 6", now),
            make_candidate("INQ-000080", "inquiry", "Cand 7", now),
        ];

        // Case 1: drops priority < 0.50, drops detail below 0.50 or matching current details,
        // drops "none" and link < 0.55, sorts by confidence DESC then ticket_key ASC, caps at 5.
        let req = TicketSuggestionsRequest {
            ticket_type: TicketType::ChangeRequest,
            title: "Deploy proxy upgrade".to_string(),
            description: "Rolling update to payments proxy".to_string(),
            priority: Some("high".to_string()),
            details: json!({
                "change_type": "normal",
                "risk_level": "low"
            }),
            existing_linked_ticket_ids: Vec::new(),
        };

        let mut answers = BTreeMap::new();
        answers.insert("priority".to_string(), choice_answer("urgent", 0.49));
        answers.insert(
            "detail__change_type".to_string(),
            choice_answer("normal", 0.95),
        );
        answers.insert(
            "detail__risk_level".to_string(),
            choice_answer("high", 0.74),
        );
        answers.insert("link__0".to_string(), choice_answer("duplicates", 0.80));
        answers.insert("link__1".to_string(), choice_answer("caused_by", 0.80));
        answers.insert("link__2".to_string(), choice_answer("none", 0.99));
        answers.insert("link__3".to_string(), choice_answer("related_to", 0.54));
        answers.insert("link__4".to_string(), choice_answer("included_in", 0.91));
        answers.insert("link__5".to_string(), choice_answer("resolved_by", 0.65));
        answers.insert("link__6".to_string(), choice_answer("related_to", 0.72));
        answers.insert("link__7".to_string(), choice_answer("related_to", 0.55));

        let resp = filter_and_build_response(&schema, &req, &candidates, &answers);
        assert!(resp.enabled);
        assert!(
            resp.priority.is_none(),
            "priority below 0.50 must be dropped"
        );
        assert_eq!(
            resp.detail_fields,
            vec![DetailFieldSuggestion {
                field: "risk_level".to_string(),
                value: "high".to_string(),
                confidence: 0.74,
            }]
        );
        assert_eq!(resp.linked_tickets.len(), 5);
        assert_eq!(
            resp.linked_tickets
                .iter()
                .map(|item| item.ticket_key.as_str())
                .collect::<Vec<_>>(),
            vec![
                "REL-000050", // 0.91
                "CHG-000020", // 0.80, alphabetically before INC-000010
                "INC-000010", // 0.80
                "INC-000070", // 0.72
                "REQ-000060", // 0.65 (INQ-000080 at 0.55 truncated by cap 5)
            ]
        );

        // Case 2: drops priority when it matches req.priority even with high confidence,
        // and drops detail_field when below 0.50.
        let mut answers_matching = BTreeMap::new();
        answers_matching.insert("priority".to_string(), choice_answer("high", 0.97));
        answers_matching.insert(
            "detail__risk_level".to_string(),
            choice_answer("medium", 0.49),
        );
        let resp_matching =
            filter_and_build_response(&schema, &req, &candidates, &answers_matching);
        assert!(resp_matching.priority.is_none());
        assert!(resp_matching.detail_fields.is_empty());
        assert!(resp_matching.linked_tickets.is_empty());

        // Case 3: keeps priority when >= 0.50 and distinct from req.priority.
        let mut answers_kept = BTreeMap::new();
        answers_kept.insert("priority".to_string(), choice_answer("urgent", 0.50));
        let resp_kept = filter_and_build_response(&schema, &req, &candidates, &answers_kept);
        assert_eq!(
            resp_kept.priority,
            Some(FieldSuggestion {
                value: "urgent".to_string(),
                confidence: 0.50,
            })
        );
    }

    #[test]
    fn formats_context_with_deterministic_details_and_candidates() {
        let now = Utc::now();
        let mut c1 = make_candidate(
            "CHG-000018",
            "change_request",
            "Upgrade payment proxy TLS library",
            now,
        );
        c1.status = "completed".to_string();
        c1.affected_service = None;
        c1.updated_at = now - Duration::hours(2);

        let candidates = vec![
            make_candidate(
                "INC-000041",
                "incident",
                "Payment gateway connection pool exhausted",
                now,
            ),
            c1,
        ];

        let schema = sample_schema();
        let req = TicketSuggestionsRequest {
            ticket_type: TicketType::Incident,
            title: "Checkout API returning 503 timeouts".to_string(),
            description: "Customers report failed payments since 14:00 UTC".to_string(),
            priority: Some("medium".to_string()),
            details: json!({
                "impact": "checkout blocked",
                "affected_service": "payments",
                "severity": null,
                "retired_note": "inactive field must be omitted",
                "unregistered_attacker_key": "must not be forwarded",
                "channel": "wrong ticket type must be omitted"
            }),
            existing_linked_ticket_ids: Vec::new(),
        };

        let ctx = format_suggestion_context(&schema, &req, &candidates, now);
        assert!(ctx.contains("Current Ticket:\n- Type: incident\n"));
        assert!(ctx.contains("- Title: Checkout API returning 503 timeouts\n"));
        assert!(ctx.contains("- Details: affected_service=payments, impact=checkout blocked\n"));
        assert!(!ctx.contains("unregistered_attacker_key"));
        assert!(!ctx.contains("retired_note"));
        assert!(!ctx.contains("channel="));
        assert!(ctx.contains("[C0] INC-000041 (incident, status: in_progress, priority: high, updated 15m ago, service: payments): Payment gateway connection pool exhausted — Candidate description\n"));
        assert!(ctx.contains("[C1] CHG-000018 (change_request, status: completed, priority: high, updated 2h ago): Upgrade payment proxy TLS library — Candidate description\n"));
    }

    #[test]
    fn caps_questions_options_criteria_and_total_context_length() {
        use crate::schema::{FieldDefinitionRecord, FieldWithOptions};
        let now = Utc::now();
        let mut fields = Vec::new();
        let long_desc = "x".repeat(900);

        // Priority with 70 options -> capped at MAX_SUGGESTION_OPTIONS_PER_FIELD (50)
        let prio_id = Uuid::now_v7();
        fields.push(FieldWithOptions {
            definition: FieldDefinitionRecord {
                id: prio_id,
                field_key: "priority".to_string(),
                label: "Priority".to_string(),
                scope: "global".to_string(),
                field_kind: "select".to_string(),
                storage_kind: "priority".to_string(),
                is_system: true,
                is_required: true,
                default_value: None,
                placeholder: None,
                display_order: 0,
                requester_visible: true,
                is_active: true,
                created_at: now,
                updated_at: now,
            },
            options: (0..70)
                .map(|i| FieldOptionRecord {
                    id: Uuid::now_v7(),
                    field_definition_id: prio_id,
                    option_key: format!("p{i:02}"),
                    label: format!("P{i:02}"),
                    description: Some(long_desc.clone()),
                    display_order: i,
                    is_active: true,
                    is_closed: false,
                    is_initial: false,
                    is_reopen_target: false,
                    created_at: now,
                    updated_at: now,
                })
                .collect(),
        });

        // 25 active select detail fields with 60 options each -> capped at 20 fields and 50 options
        for f_idx in 0..25 {
            let fid = Uuid::now_v7();
            fields.push(FieldWithOptions {
                definition: FieldDefinitionRecord {
                    id: fid,
                    field_key: format!("sel_{f_idx:02}"),
                    label: format!("Select Field {f_idx:02} {}", "L".repeat(200)),
                    scope: "incident".to_string(),
                    field_kind: "select".to_string(),
                    storage_kind: "detail".to_string(),
                    is_system: false,
                    is_required: false,
                    default_value: None,
                    placeholder: None,
                    display_order: f_idx,
                    requester_visible: false,
                    is_active: true,
                    created_at: now,
                    updated_at: now,
                },
                options: (0..60)
                    .map(|o_idx| FieldOptionRecord {
                        id: Uuid::now_v7(),
                        field_definition_id: fid,
                        option_key: format!("opt_{o_idx:02}"),
                        label: format!("Opt {o_idx:02}"),
                        description: Some(long_desc.clone()),
                        display_order: o_idx,
                        is_active: true,
                        is_closed: false,
                        is_initial: false,
                        is_reopen_target: false,
                        created_at: now,
                        updated_at: now,
                    })
                    .collect(),
            });
        }

        // Also add 120 active text detail fields to test MAX_SUGGESTION_CONTEXT_CHARS cap
        let mut huge_details = serde_json::Map::new();
        for t_idx in 0..120 {
            let key = format!("txt_{t_idx:03}");
            fields.push(FieldWithOptions {
                definition: FieldDefinitionRecord {
                    id: Uuid::now_v7(),
                    field_key: key.clone(),
                    label: key.clone(),
                    scope: "incident".to_string(),
                    field_kind: "text".to_string(),
                    storage_kind: "detail".to_string(),
                    is_system: false,
                    is_required: false,
                    default_value: None,
                    placeholder: None,
                    display_order: 100 + t_idx,
                    requester_visible: false,
                    is_active: true,
                    created_at: now,
                    updated_at: now,
                },
                options: Vec::new(),
            });
            huge_details.insert(key, json!("v".repeat(MAX_DETAIL_VALUE_CHARS)));
        }

        let schema = TicketSchemaSnapshot::from_parts(fields);
        let qs = build_suggestion_questions(&schema, TicketType::Incident, &[]);
        let detail_q_count = qs.keys().filter(|k| k.starts_with("detail__")).count();
        assert_eq!(detail_q_count, MAX_SUGGESTION_DETAIL_FIELDS);

        for (q_key, question) in &qs {
            let DecisionQuestion::Choice {
                instructions,
                criteria,
            } = question
            else {
                panic!("expected Choice for {q_key}");
            };
            assert!(
                instructions.chars().count() <= MAX_SUGGESTION_CRITERIA_CHARS,
                "{q_key} instructions exceeded cap"
            );
            assert_eq!(criteria.len(), MAX_SUGGESTION_OPTIONS_PER_FIELD);
            for desc in criteria.values() {
                assert!(
                    desc.chars().count() <= MAX_SUGGESTION_CRITERIA_CHARS,
                    "{q_key} criteria exceeded cap"
                );
            }
        }

        let req = TicketSuggestionsRequest {
            ticket_type: TicketType::Incident,
            title: "T".repeat(MAX_TITLE_CHARS),
            description: "D".repeat(MAX_DESCRIPTION_CHARS),
            priority: None,
            details: Value::Object(huge_details),
            existing_linked_ticket_ids: Vec::new(),
        };
        let ctx = format_suggestion_context(&schema, &req, &[], now);
        assert!(
            ctx.chars().count() <= MAX_SUGGESTION_CONTEXT_CHARS,
            "context length {} exceeded cap {}",
            ctx.chars().count(),
            MAX_SUGGESTION_CONTEXT_CHARS
        );
    }

    #[test]
    fn rate_limiter_enforces_per_tenant_sliding_window() {
        let limiter = SuggestionsRateLimiter::new(2);
        let tenant_a = Uuid::now_v7();
        let tenant_b = Uuid::now_v7();
        let t0 = Instant::now();

        assert!(limiter.check_and_record_at(tenant_a, t0).is_ok());
        assert!(limiter
            .check_and_record_at(tenant_a, t0 + std::time::Duration::from_secs(10))
            .is_ok());

        let retry = limiter
            .check_and_record_at(tenant_a, t0 + std::time::Duration::from_secs(15))
            .expect_err("3rd request within 60s must be limited");
        assert_eq!(retry, 45);

        // Another tenant has an independent quota
        assert!(limiter
            .check_and_record_at(tenant_b, t0 + std::time::Duration::from_secs(15))
            .is_ok());

        // Once the first request slides out of the 60s window, tenant_a is permitted again
        assert!(limiter
            .check_and_record_at(tenant_a, t0 + std::time::Duration::from_secs(60))
            .is_ok());
    }
}
