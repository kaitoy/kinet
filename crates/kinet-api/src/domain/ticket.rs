use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use utoipa::ToSchema;

use crate::domain::DomainError;
use crate::error::ApiError;

/// Maximum permitted length of a trimmed ticket title in Unicode scalar values.
pub const MAX_TICKET_TITLE_CHARS: usize = 500;

/// Maximum permitted length of a ticket description in Unicode scalar values.
pub const MAX_TICKET_DESCRIPTION_CHARS: usize = 50_000;

/// Maximum permitted length of a trimmed comment body in Unicode scalar values.
pub const MAX_COMMENT_BODY_CHARS: usize = 20_000;

/// Maximum permitted length of a single-line custom `text` detail field value in Unicode scalar values.
pub const MAX_DETAIL_TEXT_CHARS: usize = 500;

/// Maximum permitted length of a multi-line custom `textarea` detail field value in Unicode scalar values.
pub const MAX_DETAIL_TEXTAREA_CHARS: usize = 4_000;

/// Maximum permitted serialized JSON byte size for a ticket's `details` object (64 KiB).
pub const MAX_DETAILS_JSON_BYTES: usize = 65_536;

/// Validate that a trimmed ticket title does not exceed [`MAX_TICKET_TITLE_CHARS`].
pub fn validate_ticket_title(title: &str) -> Result<(), ApiError> {
    if title.chars().count() > MAX_TICKET_TITLE_CHARS {
        return Err(ApiError::Validation(format!(
            "'title' must be at most {MAX_TICKET_TITLE_CHARS} characters"
        )));
    }
    Ok(())
}

/// Validate that a ticket description does not exceed [`MAX_TICKET_DESCRIPTION_CHARS`].
pub fn validate_ticket_description(description: &str) -> Result<(), ApiError> {
    if description.chars().count() > MAX_TICKET_DESCRIPTION_CHARS {
        return Err(ApiError::Validation(format!(
            "'description' must be at most {MAX_TICKET_DESCRIPTION_CHARS} characters"
        )));
    }
    Ok(())
}

/// Validate that a trimmed comment body does not exceed [`MAX_COMMENT_BODY_CHARS`].
pub fn validate_comment_body(body: &str) -> Result<(), ApiError> {
    if body.chars().count() > MAX_COMMENT_BODY_CHARS {
        return Err(ApiError::Validation(format!(
            "'body' must be at most {MAX_COMMENT_BODY_CHARS} characters"
        )));
    }
    Ok(())
}

/// Validate that a serialized `details` JSON object does not exceed [`MAX_DETAILS_JSON_BYTES`].
pub fn validate_details_json_size(details: &Map<String, Value>) -> Result<(), ApiError> {
    let serialized_len = serde_json::to_vec(details)
        .map(|bytes| bytes.len())
        .map_err(|err| ApiError::Validation(format!("invalid details JSON: {err}")))?;
    if serialized_len > MAX_DETAILS_JSON_BYTES {
        return Err(ApiError::Validation(format!(
            "'details' JSON must be at most {MAX_DETAILS_JSON_BYTES} bytes"
        )));
    }
    Ok(())
}

/// The six supported ITSM ticket classifications in kinet.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, ToSchema, schemars::JsonSchema,
)]
#[serde(rename_all = "snake_case")]
#[schemars(inline)]
pub enum TicketType {
    Incident,
    ChangeRequest,
    Inquiry,
    Problem,
    Release,
    Request,
}

impl TicketType {
    /// Every ticket type.
    pub const ALL: [Self; 6] = [
        Self::Incident,
        Self::ChangeRequest,
        Self::Inquiry,
        Self::Problem,
        Self::Release,
        Self::Request,
    ];

    /// Parse a snake_case ticket type identifier into `TicketType`.
    pub fn parse(s: &str) -> Result<Self, DomainError> {
        match s {
            "incident" => Ok(Self::Incident),
            "change_request" => Ok(Self::ChangeRequest),
            "inquiry" => Ok(Self::Inquiry),
            "problem" => Ok(Self::Problem),
            "release" => Ok(Self::Release),
            "request" => Ok(Self::Request),
            _ => Err(DomainError::InvalidTicketType(s.to_string())),
        }
    }

    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::Incident => "incident",
            Self::ChangeRequest => "change_request",
            Self::Inquiry => "inquiry",
            Self::Problem => "problem",
            Self::Release => "release",
            Self::Request => "request",
        }
    }

    /// Whether requesters can create and see this type in the Requester Portal
    /// (`inquiry`/`request`; mirrored by the SQL `PORTAL_TICKET_TYPES` predicate).
    pub const fn is_portal(&self) -> bool {
        matches!(self, Self::Inquiry | Self::Request)
    }

    pub const fn key_prefix(&self) -> &'static str {
        match self {
            Self::Incident => "INC-",
            Self::ChangeRequest => "CHG-",
            Self::Inquiry => "INQ-",
            Self::Problem => "PRB-",
            Self::Release => "REL-",
            Self::Request => "REQ-",
        }
    }

    pub const fn default_initial_status(&self) -> &'static str {
        match self {
            Self::ChangeRequest => "draft",
            Self::Release => "planned",
            Self::Incident | Self::Inquiry | Self::Problem | Self::Request => "new",
        }
    }

    pub const fn reopen_target_status(&self) -> &'static str {
        match self {
            Self::Incident | Self::Inquiry | Self::Request => "in_progress",
            Self::Problem => "investigating",
            Self::ChangeRequest => "draft",
            Self::Release => "planned",
        }
    }

    pub const fn open_statuses(&self) -> &'static [&'static str] {
        match self {
            Self::Incident => &["new", "triaged", "in_progress", "mitigated", "resolved"],
            Self::ChangeRequest => &[
                "draft",
                "submitted",
                "scheduled",
                "in_progress",
                "completed",
            ],
            Self::Inquiry => &["new", "in_progress", "waiting_on_requester", "answered"],
            Self::Problem => &[
                "new",
                "investigating",
                "root_cause_identified",
                "known_error",
                "resolved",
            ],
            Self::Release => &["planned", "building", "ready", "deploying", "deployed"],
            Self::Request => &[
                "new",
                "triaged",
                "in_progress",
                "waiting_on_requester",
                "fulfilled",
            ],
        }
    }

    pub const fn closed_statuses(&self) -> &'static [&'static str] {
        match self {
            Self::Incident | Self::Inquiry | Self::Problem => &["closed", "cancelled"],
            Self::ChangeRequest | Self::Release => &["closed", "rolled_back", "cancelled"],
            Self::Request => &["closed", "rejected", "cancelled"],
        }
    }

    pub fn is_closed_status(&self, status: &str) -> bool {
        self.closed_statuses().contains(&status)
    }

    pub fn validate_status(&self, status: &str) -> Result<(), DomainError> {
        if self.open_statuses().contains(&status) || self.closed_statuses().contains(&status) {
            Ok(())
        } else {
            Err(DomainError::InvalidStatus {
                ticket_type: self.as_str(),
                status: status.to_string(),
            })
        }
    }

    pub fn validate_details(&self, details: &Value) -> Result<(), DomainError> {
        let Some(obj) = details.as_object() else {
            return Err(DomainError::InvalidDetails {
                ticket_type: self.as_str(),
                reason: "details must be a JSON object".to_string(),
            });
        };

        let schema = self.details_schema();
        for (key, value) in obj {
            let Some((_, kind)) = schema.iter().find(|(allowed, _)| *allowed == key.as_str())
            else {
                return Err(DomainError::InvalidDetails {
                    ticket_type: self.as_str(),
                    reason: format!("unknown key '{key}'"),
                });
            };

            if value.is_null() {
                continue;
            }

            validate_detail_value(self.as_str(), key, *kind, value)?;
        }

        Ok(())
    }

    const fn details_schema(&self) -> &'static [(&'static str, DetailFieldKind)] {
        match self {
            Self::Incident => &[
                (
                    "severity",
                    DetailFieldKind::Enum(&["sev1", "sev2", "sev3", "sev4"]),
                ),
                ("impact", DetailFieldKind::String),
                ("affected_service", DetailFieldKind::String),
                ("detected_at", DetailFieldKind::Iso8601),
                ("mitigated_at", DetailFieldKind::Iso8601),
                ("resolved_at", DetailFieldKind::Iso8601),
            ],
            Self::ChangeRequest => &[
                (
                    "change_type",
                    DetailFieldKind::Enum(&["standard", "normal", "emergency"]),
                ),
                (
                    "risk_level",
                    DetailFieldKind::Enum(&["low", "medium", "high"]),
                ),
                ("planned_start_at", DetailFieldKind::Iso8601),
                ("planned_end_at", DetailFieldKind::Iso8601),
                ("rollback_plan", DetailFieldKind::String),
            ],
            Self::Inquiry => &[
                ("category", DetailFieldKind::String),
                (
                    "channel",
                    DetailFieldKind::Enum(&["portal", "email", "chat", "phone"]),
                ),
            ],
            Self::Problem => &[
                ("root_cause", DetailFieldKind::String),
                ("workaround", DetailFieldKind::String),
                ("affected_service", DetailFieldKind::String),
            ],
            Self::Release => &[
                ("version_tag", DetailFieldKind::String),
                ("environment", DetailFieldKind::String),
                ("planned_release_at", DetailFieldKind::Iso8601),
                ("released_at", DetailFieldKind::Iso8601),
                ("release_notes", DetailFieldKind::String),
            ],
            Self::Request => &[
                ("request_category", DetailFieldKind::String),
                ("target_system", DetailFieldKind::String),
                ("requested_due_at", DetailFieldKind::Iso8601),
            ],
        }
    }
}

#[derive(Clone, Copy)]
enum DetailFieldKind {
    String,
    Iso8601,
    Enum(&'static [&'static str]),
}

fn validate_detail_value(
    ticket_type: &'static str,
    key: &str,
    kind: DetailFieldKind,
    value: &Value,
) -> Result<(), DomainError> {
    let Some(raw) = value.as_str() else {
        return Err(DomainError::InvalidDetails {
            ticket_type,
            reason: format!("field '{key}' must be a string or null"),
        });
    };

    match kind {
        DetailFieldKind::String => Ok(()),
        DetailFieldKind::Iso8601 => {
            if is_valid_iso8601(raw) {
                Ok(())
            } else {
                Err(DomainError::InvalidDetails {
                    ticket_type,
                    reason: format!("field '{key}' must be a valid ISO-8601 timestamp"),
                })
            }
        }
        DetailFieldKind::Enum(allowed) => {
            if allowed.contains(&raw) {
                Ok(())
            } else {
                Err(DomainError::InvalidDetails {
                    ticket_type,
                    reason: format!(
                        "field '{key}' has invalid value '{raw}' (expected one of: {})",
                        allowed.join(", ")
                    ),
                })
            }
        }
    }
}

/// Return whether `raw` is a valid ISO-8601 date or timestamp accepted by kinet detail fields.
pub(crate) fn is_valid_iso8601(raw: &str) -> bool {
    chrono::DateTime::parse_from_rfc3339(raw).is_ok()
        || chrono::DateTime::parse_from_str(raw, "%Y-%m-%dT%H:%M%:z").is_ok()
        || chrono::NaiveDateTime::parse_from_str(raw, "%Y-%m-%dT%H:%MZ").is_ok()
        || chrono::NaiveDateTime::parse_from_str(raw, "%Y-%m-%dT%H:%M:%S").is_ok()
        || chrono::NaiveDateTime::parse_from_str(raw, "%Y-%m-%dT%H:%M:%S%.f").is_ok()
        || chrono::NaiveDateTime::parse_from_str(raw, "%Y-%m-%dT%H:%M").is_ok()
        || chrono::NaiveDate::parse_from_str(raw, "%Y-%m-%d").is_ok()
}

impl fmt::Display for TicketType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for TicketType {
    type Err = DomainError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::parse(s)
    }
}

/// Ticket priority levels enforced by schema and API validation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum Priority {
    Urgent,
    High,
    #[default]
    Medium,
    Low,
}

impl Priority {
    /// Parse a snake_case priority identifier into `Priority`.
    pub fn parse(s: &str) -> Result<Self, DomainError> {
        match s {
            "urgent" => Ok(Self::Urgent),
            "high" => Ok(Self::High),
            "medium" => Ok(Self::Medium),
            "low" => Ok(Self::Low),
            _ => Err(DomainError::InvalidPriority(s.to_string())),
        }
    }

    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::Urgent => "urgent",
            Self::High => "high",
            Self::Medium => "medium",
            Self::Low => "low",
        }
    }
}

impl fmt::Display for Priority {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for Priority {
    type Err = DomainError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::parse(s)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parses_and_formats_all_six_ticket_types() {
        let cases = [
            ("incident", TicketType::Incident),
            ("change_request", TicketType::ChangeRequest),
            ("inquiry", TicketType::Inquiry),
            ("problem", TicketType::Problem),
            ("release", TicketType::Release),
            ("request", TicketType::Request),
        ];

        for (raw, expected) in cases {
            let parsed = TicketType::parse(raw).unwrap();
            assert_eq!(parsed, expected);
            assert_eq!(parsed.as_str(), raw);
            assert_eq!(raw.parse::<TicketType>().unwrap(), expected);
        }

        assert!(matches!(
            TicketType::parse("epic"),
            Err(DomainError::InvalidTicketType(v)) if v == "epic"
        ));
        assert!(TicketType::parse("INCIDENT").is_err());
    }

    #[test]
    fn provides_exact_key_prefixes() {
        assert_eq!(TicketType::Incident.key_prefix(), "INC-");
        assert_eq!(TicketType::ChangeRequest.key_prefix(), "CHG-");
        assert_eq!(TicketType::Inquiry.key_prefix(), "INQ-");
        assert_eq!(TicketType::Problem.key_prefix(), "PRB-");
        assert_eq!(TicketType::Release.key_prefix(), "REL-");
        assert_eq!(TicketType::Request.key_prefix(), "REQ-");
    }

    #[test]
    fn provides_default_initial_and_reopen_target_statuses() {
        assert_eq!(TicketType::Incident.default_initial_status(), "new");
        assert_eq!(TicketType::ChangeRequest.default_initial_status(), "draft");
        assert_eq!(TicketType::Inquiry.default_initial_status(), "new");
        assert_eq!(TicketType::Problem.default_initial_status(), "new");
        assert_eq!(TicketType::Release.default_initial_status(), "planned");
        assert_eq!(TicketType::Request.default_initial_status(), "new");

        assert_eq!(TicketType::Incident.reopen_target_status(), "in_progress");
        assert_eq!(TicketType::Inquiry.reopen_target_status(), "in_progress");
        assert_eq!(TicketType::Request.reopen_target_status(), "in_progress");
        assert_eq!(TicketType::Problem.reopen_target_status(), "investigating");
        assert_eq!(TicketType::ChangeRequest.reopen_target_status(), "draft");
        assert_eq!(TicketType::Release.reopen_target_status(), "planned");
    }

    #[test]
    fn validates_open_and_closed_statuses_per_ticket_type() {
        struct StatusSpec {
            ticket_type: TicketType,
            open: &'static [&'static str],
            closed: &'static [&'static str],
            invalid: &'static [&'static str],
        }

        let specs = [
            StatusSpec {
                ticket_type: TicketType::Incident,
                open: &["new", "triaged", "in_progress", "mitigated", "resolved"],
                closed: &["closed", "cancelled"],
                invalid: &[
                    "deployed",
                    "draft",
                    "investigating",
                    "waiting_on_requester",
                    "rolled_back",
                    "rejected",
                ],
            },
            StatusSpec {
                ticket_type: TicketType::ChangeRequest,
                open: &[
                    "draft",
                    "submitted",
                    "scheduled",
                    "in_progress",
                    "completed",
                ],
                closed: &["closed", "rolled_back", "cancelled"],
                invalid: &["new", "triaged", "mitigated", "planned", "rejected"],
            },
            StatusSpec {
                ticket_type: TicketType::Inquiry,
                open: &["new", "in_progress", "waiting_on_requester", "answered"],
                closed: &["closed", "cancelled"],
                invalid: &["triaged", "mitigated", "draft", "fulfilled", "rejected"],
            },
            StatusSpec {
                ticket_type: TicketType::Problem,
                open: &[
                    "new",
                    "investigating",
                    "root_cause_identified",
                    "known_error",
                    "resolved",
                ],
                closed: &["closed", "cancelled"],
                invalid: &[
                    "triaged",
                    "in_progress",
                    "mitigated",
                    "draft",
                    "rolled_back",
                ],
            },
            StatusSpec {
                ticket_type: TicketType::Release,
                open: &["planned", "building", "ready", "deploying", "deployed"],
                closed: &["closed", "rolled_back", "cancelled"],
                invalid: &["new", "draft", "in_progress", "resolved", "rejected"],
            },
            StatusSpec {
                ticket_type: TicketType::Request,
                open: &[
                    "new",
                    "triaged",
                    "in_progress",
                    "waiting_on_requester",
                    "fulfilled",
                ],
                closed: &["closed", "rejected", "cancelled"],
                invalid: &["mitigated", "answered", "draft", "rolled_back", "deployed"],
            },
        ];

        for spec in specs {
            let tt = spec.ticket_type;
            assert_eq!(tt.open_statuses(), spec.open);
            assert_eq!(tt.closed_statuses(), spec.closed);

            for s in spec.open {
                assert!(
                    tt.validate_status(s).is_ok(),
                    "{tt} should accept open status {s}"
                );
                assert!(
                    !tt.is_closed_status(s),
                    "{tt} status {s} must not be closed"
                );
            }
            for s in spec.closed {
                assert!(
                    tt.validate_status(s).is_ok(),
                    "{tt} should accept closed status {s}"
                );
                assert!(tt.is_closed_status(s), "{tt} status {s} must be closed");
            }
            for s in spec.invalid {
                assert!(
                    matches!(
                        tt.validate_status(s),
                        Err(DomainError::InvalidStatus { ticket_type, .. }) if ticket_type == tt.as_str()
                    ),
                    "{tt} must reject cross-type/invalid status {s}"
                );
                assert!(!tt.is_closed_status(s));
            }
        }
    }

    #[test]
    fn validates_details_for_all_six_ticket_types() {
        // Empty object is valid for every type
        for tt in TicketType::ALL {
            assert!(tt.validate_details(&json!({})).is_ok());
            // Non-object details rejected
            for non_obj in [json!(null), json!([]), json!("str"), json!(42), json!(true)] {
                assert!(tt.validate_details(&non_obj).is_err());
            }
            // Unknown keys rejected (even with null value)
            assert!(tt.validate_details(&json!({"unknown_field": "x"})).is_err());
            assert!(tt
                .validate_details(&json!({"unknown_field": null}))
                .is_err());
        }

        // Incident
        assert!(TicketType::Incident
            .validate_details(&json!({
                "severity": "sev1",
                "impact": "checkout down",
                "affected_service": "payments",
                "detected_at": "2026-12-05T07:36:40Z",
                "mitigated_at": "2026-12-05T17:00:00+09:00",
                "resolved_at": null
            }))
            .is_ok());
        for sev in ["sev1", "sev2", "sev3", "sev4"] {
            assert!(TicketType::Incident
                .validate_details(&json!({"severity": sev}))
                .is_ok());
        }
        assert!(TicketType::Incident
            .validate_details(&json!({"severity": "sev9"}))
            .is_err());
        assert!(TicketType::Incident
            .validate_details(&json!({"severity": 1}))
            .is_err());
        assert!(TicketType::Incident
            .validate_details(&json!({"impact": 123}))
            .is_err());
        assert!(TicketType::Incident
            .validate_details(&json!({"detected_at": "not-a-timestamp"}))
            .is_err());
        assert!(TicketType::Incident
            .validate_details(&json!({"detected_at": ""}))
            .is_err());
        assert!(TicketType::Incident
            .validate_details(&json!({"detected_at": "2026-12-05T16:36"}))
            .is_ok());
        assert!(TicketType::Incident
            .validate_details(&json!({"detected_at": "2026-12-05T07:36:40.123Z"}))
            .is_ok());

        // Change Request
        assert!(TicketType::ChangeRequest
            .validate_details(&json!({
                "change_type": "emergency",
                "risk_level": "high",
                "planned_start_at": "2026-12-06T01:00:00Z",
                "planned_end_at": "2026-12-06T02:00:00Z",
                "rollback_plan": "Revert Helm chart"
            }))
            .is_ok());
        for ct in ["standard", "normal", "emergency"] {
            assert!(TicketType::ChangeRequest
                .validate_details(&json!({"change_type": ct}))
                .is_ok());
        }
        for rl in ["low", "medium", "high"] {
            assert!(TicketType::ChangeRequest
                .validate_details(&json!({"risk_level": rl}))
                .is_ok());
        }
        assert!(TicketType::ChangeRequest
            .validate_details(&json!({"change_type": "major"}))
            .is_err());
        assert!(TicketType::ChangeRequest
            .validate_details(&json!({"risk_level": "critical"}))
            .is_err());
        assert!(TicketType::ChangeRequest
            .validate_details(&json!({"rollback_plan": null}))
            .is_ok());

        // Inquiry
        assert!(TicketType::Inquiry
            .validate_details(&json!({
                "category": "billing",
                "channel": "portal"
            }))
            .is_ok());
        for ch in ["portal", "email", "chat", "phone"] {
            assert!(TicketType::Inquiry
                .validate_details(&json!({"channel": ch}))
                .is_ok());
        }
        assert!(TicketType::Inquiry
            .validate_details(&json!({"channel": "slack"}))
            .is_err());

        // Problem
        assert!(TicketType::Problem
            .validate_details(&json!({
                "root_cause": "Connection pool exhaustion",
                "workaround": "Restart worker pods",
                "affected_service": "auth-api"
            }))
            .is_ok());
        assert!(TicketType::Problem
            .validate_details(&json!({"severity": "sev1"}))
            .is_err());

        // Release
        assert!(TicketType::Release
            .validate_details(&json!({
                "version_tag": "v1.4.2",
                "environment": "production",
                "planned_release_at": "2026-12-07T10:00:00Z",
                "released_at": null,
                "release_notes": "Bug fixes"
            }))
            .is_ok());
        assert!(TicketType::Release
            .validate_details(&json!({"version_tag": 142}))
            .is_err());

        // Request
        assert!(TicketType::Request
            .validate_details(&json!({
                "request_category": "access",
                "target_system": "github",
                "requested_due_at": "2026-12-10"
            }))
            .is_ok());
        assert!(TicketType::Request
            .validate_details(&json!({"target_system": false}))
            .is_err());
    }

    #[test]
    fn validates_all_eight_iso8601_detail_timestamp_fields() {
        let timestamp_fields = [
            (TicketType::Incident, "detected_at"),
            (TicketType::Incident, "mitigated_at"),
            (TicketType::Incident, "resolved_at"),
            (TicketType::ChangeRequest, "planned_start_at"),
            (TicketType::ChangeRequest, "planned_end_at"),
            (TicketType::Release, "planned_release_at"),
            (TicketType::Release, "released_at"),
            (TicketType::Request, "requested_due_at"),
        ];

        let valid_values = [
            "2026-12-06",
            "2026-12-06T01:00",
            "2026-12-06T01:00Z",
            "2026-12-06T10:00+09:00",
            "2026-12-06T10:00-05:30",
            "2026-12-06T01:00:00Z",
            "2026-12-06T01:00:00.123Z",
        ];

        let invalid_values = [
            "not-a-date",
            "",
            "2026-02-30",
            "2026-12-06T25:00Z",
            "2026-12-06T10:00+25:00",
        ];

        for (ticket_type, field) in timestamp_fields {
            for valid in valid_values {
                assert!(
                    ticket_type
                        .validate_details(&json!({ field: valid }))
                        .is_ok(),
                    "{ticket_type}.{field} should accept valid ISO-8601 value '{valid}'"
                );
            }
            for invalid in invalid_values {
                assert!(
                    ticket_type
                        .validate_details(&json!({ field: invalid }))
                        .is_err(),
                    "{ticket_type}.{field} must reject invalid ISO-8601 value '{invalid}'"
                );
            }
        }
    }

    #[test]
    fn parses_and_formats_priority() {
        for (raw, expected) in [
            ("urgent", Priority::Urgent),
            ("high", Priority::High),
            ("medium", Priority::Medium),
            ("low", Priority::Low),
        ] {
            let parsed = Priority::parse(raw).unwrap();
            assert_eq!(parsed, expected);
            assert_eq!(parsed.as_str(), raw);
        }
        assert_eq!(Priority::default(), Priority::Medium);
        assert!(matches!(
            Priority::parse("blocker"),
            Err(DomainError::InvalidPriority(v)) if v == "blocker"
        ));
    }
}
