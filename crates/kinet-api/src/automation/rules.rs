//! What rules consist of, what makes them valid, and when their conditions match.

use std::collections::{BTreeMap, HashSet};
use std::str::FromStr;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use sqlx::{Postgres, Transaction};
use utoipa::ToSchema;
use uuid::Uuid;

use super::routes::AutomationRuleRequest;
use crate::approvals::comparable_text;
use crate::domain::{validate_comment_body, CommentVisibility, LinkType, TicketType};
use crate::error::ApiError;
use crate::schema::TicketSchemaSnapshot;
use crate::sync::upload::{ensure_active_group, ensure_assignable};

const MAX_CONDITIONS: usize = 20;
const MAX_VALUES: usize = 50;
const MAX_VALUE_CHARS: usize = 200;
const MAX_ACTIONS: usize = 20;
const MAX_RECIPIENTS: usize = 100;
const MAX_MESSAGE_CHARS: usize = 2000;
/// A year.
const MAX_IDLE_HOURS: i32 = 8760;

/// What sets a rule off.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema, sqlx::Type)]
#[serde(rename_all = "snake_case")]
#[sqlx(type_name = "text", rename_all = "snake_case")]
pub enum AutomationTrigger {
    /// A ticket was created.
    TicketCreated,
    /// Any field of a ticket changed, including its status.
    TicketUpdated,
    /// The status of a ticket changed.
    StatusChanged,
    /// Someone commented on a ticket.
    CommentAdded,
    /// A ticket was linked to another one. The rule looks at the ticket the link starts from.
    LinkAdded,
    /// A ticket has been in a status for `idle_hours`, and the requester has not commented in that
    /// time. A condition has to name the status. The rule runs once until the status changes or the
    /// requester comments.
    StatusIdle,
}

impl AutomationTrigger {
    pub(super) const fn as_str(self) -> &'static str {
        match self {
            Self::TicketCreated => "ticket_created",
            Self::TicketUpdated => "ticket_updated",
            Self::StatusChanged => "status_changed",
            Self::CommentAdded => "comment_added",
            Self::LinkAdded => "link_added",
            Self::StatusIdle => "status_idle",
        }
    }

    /// Names of the triggers that the audit log entry of a change stands for.
    pub(crate) fn of_audit_action(action: &str) -> Vec<&'static str> {
        let triggers: &[Self] = match action {
            "created" => &[Self::TicketCreated],
            "updated" => &[Self::TicketUpdated],
            "status_changed" | "reopened" => &[Self::StatusChanged, Self::TicketUpdated],
            "comment_added" => &[Self::CommentAdded],
            "link_added" => &[Self::LinkAdded],
            _ => &[],
        };
        triggers.iter().map(|trigger| trigger.as_str()).collect()
    }
}

/// How a condition compares the field with its values. Text is compared without regard to case.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum ConditionOp {
    /// The field equals one of the values.
    Is,
    /// The field equals none of the values.
    IsNot,
    /// The text of the field contains one of the values.
    Contains,
    /// The field has no value.
    IsEmpty,
    /// The field has a value.
    IsNotEmpty,
}

/// One condition of a rule; all of them have to match.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct AutomationCondition {
    /// `ticket_type`, `status`, `priority`, `assignee_id`, `assignee_group_id`,
    /// `requester_email_domain`, `title`, `description`, `details.<field key>`, or, with the
    /// `comment_added` trigger, `comment_visibility` and `comment_author` (`requester`, `staff`).
    pub field: String,
    /// How to compare.
    pub op: ConditionOp,
    /// Values to compare with; none for `is_empty` and `is_not_empty`.
    #[serde(default)]
    pub values: Vec<String>,
}

/// One thing that a rule does. All field changes together are one edit, and comments follow it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum AutomationAction {
    /// Change a field of the ticket.
    SetField {
        /// `status`, `priority`, `assignee_id`, `assignee_group_id`, or `details.<field key>`.
        field: String,
        /// New value; `null` clears the field.
        value: Value,
    },
    /// Comment on the ticket.
    AddComment {
        /// Who can see the comment.
        visibility: CommentVisibility,
        /// Text of the comment. `{{ticket_key}}` and `{{title}}` stand for those of the ticket.
        body: String,
    },
    /// Change the open tickets that are linked with the ticket, in either direction.
    UpdateLinkedTickets {
        /// Only tickets of these types; all if empty.
        #[serde(default)]
        ticket_types: Vec<TicketType>,
        /// Only tickets with one of these links; any if empty.
        #[serde(default)]
        link_types: Vec<LinkType>,
        /// Status to move them to.
        #[serde(default)]
        status: Option<String>,
        /// Comment to add to them.
        #[serde(default)]
        comment: Option<LinkedComment>,
    },
    /// Notify operators and admins, in the app and by email as they prefer.
    Notify {
        /// Users to notify.
        #[serde(default)]
        user_ids: Vec<Uuid>,
        /// User groups whose members to notify.
        #[serde(default)]
        group_ids: Vec<Uuid>,
        /// What to tell them, with the same placeholders as comments.
        message: String,
    },
}

/// Comment that a rule adds to linked tickets.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct LinkedComment {
    /// Who can see the comment.
    pub visibility: CommentVisibility,
    /// Text of the comment. `{{ticket_key}}` and `{{title}}` stand for those of the ticket that set
    /// the rule off.
    pub body: String,
}

/// A parsed `field` of a condition.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Field<'a> {
    TicketType,
    Status,
    Priority,
    Assignee,
    AssigneeGroup,
    RequesterEmailDomain,
    Title,
    Description,
    CommentVisibility,
    CommentAuthor,
    Detail(&'a str),
}

impl<'a> Field<'a> {
    fn parse(raw: &'a str) -> Option<Self> {
        Some(match raw {
            "ticket_type" => Self::TicketType,
            "status" => Self::Status,
            "priority" => Self::Priority,
            "assignee_id" => Self::Assignee,
            "assignee_group_id" => Self::AssigneeGroup,
            "requester_email_domain" => Self::RequesterEmailDomain,
            "title" => Self::Title,
            "description" => Self::Description,
            "comment_visibility" => Self::CommentVisibility,
            "comment_author" => Self::CommentAuthor,
            _ => Self::Detail(raw.strip_prefix("details.")?),
        })
    }

    const fn is_free_text(self) -> bool {
        matches!(
            self,
            Self::RequesterEmailDomain | Self::Title | Self::Description | Self::Detail(_)
        )
    }
}

fn invalid<T>(message: impl Into<String>) -> Result<T, ApiError> {
    Err(ApiError::Validation(message.into()))
}

/// Check what a rule consists of, and tidy up its texts.
///
/// With `check_references`, everything it refers to has to exist and be active, which a disabled
/// rule does not need.
pub(super) async fn validate(
    tx: &mut Transaction<'_, Postgres>,
    schema: &TicketSchemaSnapshot,
    tenant_id: Uuid,
    rule: &mut AutomationRuleRequest,
    check_references: bool,
) -> Result<(), ApiError> {
    if rule.conditions.len() > MAX_CONDITIONS {
        return invalid(format!("at most {MAX_CONDITIONS} conditions are allowed"));
    }
    if rule.actions.is_empty() || rule.actions.len() > MAX_ACTIONS {
        return invalid(format!("1..={MAX_ACTIONS} actions are required"));
    }
    for condition in &mut rule.conditions {
        tidy_condition(rule.trigger_type, condition)?;
    }
    match (rule.trigger_type, rule.idle_hours) {
        (AutomationTrigger::StatusIdle, Some(1..=MAX_IDLE_HOURS)) => {
            if idle_statuses(&rule.conditions).is_empty() {
                return invalid("the trigger 'status_idle' needs a condition 'status' 'is'");
            }
        }
        (AutomationTrigger::StatusIdle, _) => {
            return invalid(format!("idle_hours must be 1..={MAX_IDLE_HOURS}"));
        }
        (_, None) => {}
        (_, Some(_)) => return invalid("idle_hours needs the trigger 'status_idle'"),
    }
    let mut fields = HashSet::new();
    for action in &mut rule.actions {
        match action {
            AutomationAction::SetField { field, .. } => {
                if !fields.insert(field.clone()) {
                    return invalid(format!("'{field}' is set twice"));
                }
            }
            AutomationAction::AddComment { body, .. } => tidy_comment(body)?,
            AutomationAction::UpdateLinkedTickets {
                status, comment, ..
            } => {
                if status.is_none() && comment.is_none() {
                    return invalid("linked tickets need a status or a comment");
                }
                if let Some(comment) = comment {
                    tidy_comment(&mut comment.body)?;
                }
            }
            AutomationAction::Notify {
                user_ids,
                group_ids,
                message,
            } => {
                *message = message.trim().to_string();
                if message.is_empty() || message.chars().count() > MAX_MESSAGE_CHARS {
                    return invalid(format!(
                        "the message must be 1..={MAX_MESSAGE_CHARS} characters"
                    ));
                }
                if !(1..=MAX_RECIPIENTS).contains(&(user_ids.len() + group_ids.len())) {
                    return invalid(format!(
                        "1..={MAX_RECIPIENTS} users and groups to notify are required"
                    ));
                }
            }
        }
    }

    // Types of the tickets that the rule can match.
    let ticket_types: Vec<TicketType> = TicketType::ALL
        .into_iter()
        .filter(|ticket_type| {
            rule.conditions
                .iter()
                .filter(|condition| condition.field == "ticket_type")
                .all(|condition| matches(condition, &[ticket_type.as_str().to_string()]))
        })
        .collect();
    if check_references {
        for condition in &rule.conditions {
            check_condition(tx, schema, tenant_id, &ticket_types, condition).await?;
        }
    }
    for action in &rule.actions {
        match action {
            AutomationAction::SetField { field, value } => {
                check_change(
                    tx,
                    schema,
                    tenant_id,
                    &ticket_types,
                    field,
                    value,
                    check_references,
                )
                .await?;
            }
            AutomationAction::UpdateLinkedTickets {
                ticket_types,
                status: Some(status),
                ..
            } if check_references => {
                let all = ticket_types.is_empty();
                let types = if all {
                    &TicketType::ALL[..]
                } else {
                    ticket_types
                };
                any_type(types, |ticket_type| {
                    schema.validate_status(ticket_type, status, None)
                })?;
            }
            AutomationAction::Notify {
                user_ids,
                group_ids,
                ..
            } if check_references => {
                check_recipients(tx, tenant_id, user_ids).await?;
                for group_id in group_ids {
                    ensure_active_group(tx, tenant_id, *group_id).await?;
                }
            }
            _ => {}
        }
    }
    Ok(())
}

/// Statuses that a `status_idle` rule watches.
pub(super) fn idle_statuses(conditions: &[AutomationCondition]) -> &[String] {
    conditions
        .iter()
        .find(|condition| condition.field == "status" && condition.op == ConditionOp::Is)
        .map(|condition| condition.values.as_slice())
        .unwrap_or_default()
}

fn tidy_comment(body: &mut String) -> Result<(), ApiError> {
    *body = body.trim().to_string();
    if body.is_empty() {
        return invalid("the comment must not be empty");
    }
    validate_comment_body(body)
}

/// Check that all users can get notifications of rules: active operators and admins.
async fn check_recipients(
    tx: &mut Transaction<'_, Postgres>,
    tenant_id: Uuid,
    user_ids: &[Uuid],
) -> Result<(), ApiError> {
    let known: Vec<Uuid> = sqlx::query_scalar(
        "SELECT id FROM users
         WHERE id = ANY($1) AND tenant_id = $2 AND is_active AND role IN ('operator', 'admin')",
    )
    .bind(user_ids)
    .bind(tenant_id)
    .fetch_all(&mut **tx)
    .await?;
    match user_ids.iter().find(|id| !known.contains(id)) {
        Some(id) => invalid(format!("'{id}' is not an active operator or admin")),
        None => Ok(()),
    }
}

fn tidy_condition(
    trigger: AutomationTrigger,
    condition: &mut AutomationCondition,
) -> Result<(), ApiError> {
    let name = &condition.field;
    let Some(field) = Field::parse(name) else {
        return invalid(format!("unknown condition field '{name}'"));
    };
    if matches!(field, Field::CommentVisibility | Field::CommentAuthor)
        && trigger != AutomationTrigger::CommentAdded
    {
        return invalid(format!("'{name}' needs the trigger 'comment_added'"));
    }
    if condition.op == ConditionOp::Contains && !field.is_free_text() {
        return invalid(format!("'{name}' does not support 'contains'"));
    }
    if matches!(condition.op, ConditionOp::IsEmpty | ConditionOp::IsNotEmpty) {
        if !condition.values.is_empty() {
            return invalid(format!("the condition on '{name}' must not have values"));
        }
        return Ok(());
    }
    if condition.values.is_empty() || condition.values.len() > MAX_VALUES {
        return invalid(format!(
            "the condition on '{name}' needs 1..={MAX_VALUES} values"
        ));
    }
    for value in &mut condition.values {
        *value = value.trim().to_string();
        if value.is_empty() || value.chars().count() > MAX_VALUE_CHARS {
            return invalid(format!(
                "the values of '{name}' must be 1..={MAX_VALUE_CHARS} characters"
            ));
        }
    }
    Ok(())
}

async fn check_condition(
    tx: &mut Transaction<'_, Postgres>,
    schema: &TicketSchemaSnapshot,
    tenant_id: Uuid,
    ticket_types: &[TicketType],
    condition: &AutomationCondition,
) -> Result<(), ApiError> {
    let name = &condition.field;
    let Some(field) = Field::parse(name) else {
        return invalid(format!("unknown condition field '{name}'"));
    };
    if let Field::Detail(key) = field {
        if !ticket_types
            .iter()
            .any(|ticket_type| schema.active_detail_field(*ticket_type, key).is_some())
        {
            return invalid(format!("no matching ticket has an active field '{key}'"));
        }
    }
    for value in &condition.values {
        match field {
            Field::TicketType => {
                TicketType::parse(value)?;
            }
            Field::Status => any_type(ticket_types, |ticket_type| {
                schema.validate_status(ticket_type, value, None)
            })?,
            Field::Priority => schema.validate_priority(value, None)?,
            Field::Assignee => {
                ensure_active_assignee(tx, tenant_id, parse_uuid(name, value)?).await?;
            }
            Field::AssigneeGroup => {
                ensure_active_group(tx, tenant_id, parse_uuid(name, value)?).await?;
            }
            Field::CommentVisibility => {
                CommentVisibility::parse(value)?;
            }
            Field::CommentAuthor if !matches!(value.as_str(), "requester" | "staff") => {
                return invalid(format!("'{name}' must be 'requester' or 'staff'"));
            }
            _ => {}
        }
    }
    Ok(())
}

async fn check_change(
    tx: &mut Transaction<'_, Postgres>,
    schema: &TicketSchemaSnapshot,
    tenant_id: Uuid,
    ticket_types: &[TicketType],
    field: &str,
    value: &Value,
    check_references: bool,
) -> Result<(), ApiError> {
    match (Field::parse(field), value) {
        (Some(Field::Assignee | Field::AssigneeGroup), Value::Null) => Ok(()),
        (Some(Field::Status | Field::Priority | Field::Assignee | Field::AssigneeGroup), value)
            if !value.is_string() =>
        {
            invalid(format!("invalid value for '{field}'"))
        }
        (
            Some(
                Field::Status
                | Field::Priority
                | Field::Assignee
                | Field::AssigneeGroup
                | Field::Detail(_),
            ),
            _,
        ) if !check_references => Ok(()),
        (Some(Field::Status), Value::String(status)) => any_type(ticket_types, |ticket_type| {
            schema.validate_status(ticket_type, status, None)
        }),
        (Some(Field::Priority), Value::String(priority)) => {
            schema.validate_priority(priority, None)
        }
        (Some(Field::Assignee), Value::String(id)) => {
            ensure_active_assignee(tx, tenant_id, parse_uuid(field, id)?).await
        }
        (Some(Field::AssigneeGroup), Value::String(id)) => {
            ensure_active_group(tx, tenant_id, parse_uuid(field, id)?).await
        }
        (Some(Field::Detail(key)), _) => any_type(ticket_types, |ticket_type| {
            if schema.active_detail_field(ticket_type, key).is_none() {
                return invalid(format!("no matching ticket has an active field '{key}'"));
            }
            let after = Map::from_iter([(key.to_string(), value.clone())]);
            let touched = HashSet::from([key.to_string()]);
            schema.validate_details_for_patch(ticket_type, &Map::new(), &after, &touched)
        }),
        _ => invalid(format!("rules cannot set '{field}'")),
    }
}

/// Check something for the ticket types of a rule, where one type that is fine is enough.
fn any_type(
    ticket_types: &[TicketType],
    check: impl Fn(TicketType) -> Result<(), ApiError>,
) -> Result<(), ApiError> {
    let mut result = invalid("the conditions match no ticket type");
    for ticket_type in ticket_types {
        result = check(*ticket_type);
        if result.is_ok() {
            break;
        }
    }
    result
}

/// Check that rules can assign tickets to a user. Stricter than for people, who may upload a change
/// that they made offline before the user was deactivated.
pub(super) async fn ensure_active_assignee(
    tx: &mut Transaction<'_, Postgres>,
    tenant_id: Uuid,
    user_id: Uuid,
) -> Result<(), ApiError> {
    ensure_assignable(tx, tenant_id, user_id).await?;
    let active: bool =
        sqlx::query_scalar("SELECT is_active FROM users WHERE id = $1 AND tenant_id = $2")
            .bind(user_id)
            .bind(tenant_id)
            .fetch_one(&mut **tx)
            .await?;
    if !active {
        return invalid(format!("referenced assignee_id '{user_id}' is inactive"));
    }
    Ok(())
}

pub(super) fn parse_uuid(field: &str, value: &str) -> Result<Uuid, ApiError> {
    Uuid::from_str(value).or_else(|_| invalid(format!("'{field}' must be a UUID")))
}

/// What conditions can look at, by field.
pub(super) type Facts = BTreeMap<String, Value>;

/// Texts of a JSON value: one per entry of a list, none for an empty value.
fn texts(value: &Value) -> Vec<String> {
    let values = match value {
        Value::Null => &[],
        Value::Array(items) => items.as_slice(),
        other => std::slice::from_ref(other),
    };
    let texts = values.iter().map(comparable_text);
    texts.filter(|text| !text.is_empty()).collect()
}

/// Whether a condition matches, given the texts of its field.
fn matches(condition: &AutomationCondition, actual: &[String]) -> bool {
    let any = |compare: fn(&str, &str) -> bool| {
        condition.values.iter().any(|expected| {
            let expected = expected.trim().to_lowercase();
            actual.iter().any(|actual| compare(actual, &expected))
        })
    };
    match condition.op {
        ConditionOp::Is => any(|actual, expected| actual == expected),
        ConditionOp::IsNot => !any(|actual, expected| actual == expected),
        ConditionOp::Contains => any(|actual, expected| actual.contains(expected)),
        ConditionOp::IsEmpty => actual.is_empty(),
        ConditionOp::IsNotEmpty => !actual.is_empty(),
    }
}

/// Whether each of the conditions matches.
pub(super) fn evaluate(conditions: &[AutomationCondition], facts: &Facts) -> Vec<bool> {
    conditions
        .iter()
        .map(|condition| {
            let actual = facts.get(&condition.field).map(texts);
            matches(condition, &actual.unwrap_or_default())
        })
        .collect()
}

/// Whether all of the conditions match.
pub(super) fn all_match(conditions: &[AutomationCondition], facts: &Facts) -> bool {
    evaluate(conditions, facts)
        .into_iter()
        .all(|matches| matches)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn check(op: ConditionOp, values: &[&str], actual: Value) -> bool {
        let condition = AutomationCondition {
            field: "title".to_string(),
            op,
            values: values.iter().map(ToString::to_string).collect(),
        };
        matches(&condition, &texts(&actual))
    }

    #[test]
    fn conditions_compare_texts_lists_and_empty_values() {
        use ConditionOp::*;
        assert!(check(Is, &["a", " VPN "], json!("vpn")));
        assert!(!check(Is, &["vp"], json!("vpn")));
        assert!(!check(Is, &["a"], Value::Null));
        assert!(check(Is, &["b"], json!(["a", "b"])));
        assert!(!check(IsNot, &["b"], json!(["a", "b"])));
        assert!(check(IsNot, &["b"], Value::Null));
        assert!(check(Is, &["true"], json!(true)));
        assert!(check(Is, &["42"], json!(42)));
        assert!(check(Contains, &["PN i"], json!("VPN is down")));
        assert!(!check(Contains, &["x"], Value::Null));
        for (value, empty) in [
            (Value::Null, true),
            (json!(" "), true),
            (json!([]), true),
            (json!(false), false),
            (json!("x"), false),
        ] {
            assert_eq!(check(IsEmpty, &[], value.clone()), empty, "{value}");
            assert_eq!(check(IsNotEmpty, &[], value.clone()), !empty, "{value}");
        }
    }

    #[test]
    fn a_condition_on_a_field_the_ticket_lacks_sees_it_as_empty() {
        let condition = |op| AutomationCondition {
            field: "details.severity".to_string(),
            op,
            values: Vec::new(),
        };
        let conditions = [
            condition(ConditionOp::IsEmpty),
            condition(ConditionOp::IsNotEmpty),
        ];
        assert_eq!(evaluate(&conditions, &Facts::new()), [true, false]);
    }
}
