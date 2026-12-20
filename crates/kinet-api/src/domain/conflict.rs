use serde_json::{Map, Value};
use uuid::Uuid;

use crate::error::FieldConflict;

/// Authoritative server-side ticket state read inside `SELECT ... FOR UPDATE`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TicketSnapshot {
    pub version: i32,
    pub title: String,
    pub description: String,
    pub status: String,
    pub priority: String,
    pub assignee_id: Option<Uuid>,
    pub assignee_group_id: Option<Uuid>,
    pub requester_id: Option<Uuid>,
    pub requester_email: Option<String>,
    pub requester_name: Option<String>,
    pub details: Map<String, Value>,
}

/// Client PATCH payload containing only the columns/keys touched by the caller.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TicketPatch {
    pub title: Option<String>,
    pub description: Option<String>,
    pub status: Option<String>,
    pub priority: Option<String>,
    pub assignee_id: Option<Option<Uuid>>,
    pub assignee_group_id: Option<Option<Uuid>>,
    pub requester_id: Option<Option<Uuid>>,
    pub requester_email: Option<Option<String>>,
    pub requester_name: Option<Option<String>>,
    pub details: Option<Map<String, Value>>,
}

/// Final resolved fields to persist along with field-level audit diffs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MergedTicketFields {
    pub title: String,
    pub description: String,
    pub status: String,
    pub priority: String,
    pub assignee_id: Option<Uuid>,
    pub assignee_group_id: Option<Uuid>,
    pub requester_id: Option<Uuid>,
    pub requester_email: Option<String>,
    pub requester_name: Option<String>,
    pub details: Map<String, Value>,
    pub field_diffs: Map<String, Value>,
}

/// Resolution result for an optimistic-locking PATCH operation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MergeOutcome {
    /// Client's `expected_version` matched the server row version.
    Applied(MergedTicketFields),
    /// Server row advanced, but client edits were disjoint from server edits and merged cleanly.
    Merged(MergedTicketFields),
}

impl MergeOutcome {
    pub fn fields(&self) -> &MergedTicketFields {
        match self {
            Self::Applied(fields) | Self::Merged(fields) => fields,
        }
    }

    pub fn into_fields(self) -> MergedTicketFields {
        match self {
            Self::Applied(fields) | Self::Merged(fields) => fields,
        }
    }
}

/// Parse a `details` JSON value arriving as either a JSON object or a JSON-encoded string
/// (PowerSync stores `details` in SQLite as `TEXT`).
pub fn parse_details_value(value: &Value) -> Option<Map<String, Value>> {
    match value {
        Value::Object(map) => Some(map.clone()),
        Value::String(raw) => match serde_json::from_str::<Value>(raw) {
            Ok(Value::Object(map)) => Some(map),
            _ => None,
        },
        _ => None,
    }
}

/// Resolve a client ticket PATCH against the current authoritative snapshot using 3-way merge
/// across top-level columns and individual keys inside the `details` JSONB object.
pub fn resolve_ticket_patch(
    current: &TicketSnapshot,
    expected_version: i32,
    patch: &TicketPatch,
    previous: &Map<String, Value>,
) -> Result<MergeOutcome, Vec<FieldConflict>> {
    let mut ctx = MergeContext {
        version_matches: expected_version == current.version,
        previous,
        conflicts: Vec::new(),
        field_diffs: Map::new(),
    };

    let title = ctx.resolve_string("title", &current.title, patch.title.as_ref());
    let description = ctx.resolve_string(
        "description",
        &current.description,
        patch.description.as_ref(),
    );
    let status = ctx.resolve_string("status", &current.status, patch.status.as_ref());
    let priority = ctx.resolve_string("priority", &current.priority, patch.priority.as_ref());
    let assignee_id = ctx.resolve_uuid_opt(
        "assignee_id",
        current.assignee_id,
        patch.assignee_id.as_ref(),
    );
    let assignee_group_id = ctx.resolve_uuid_opt(
        "assignee_group_id",
        current.assignee_group_id,
        patch.assignee_group_id.as_ref(),
    );
    let requester_id = ctx.resolve_uuid_opt(
        "requester_id",
        current.requester_id,
        patch.requester_id.as_ref(),
    );
    let requester_email = ctx.resolve_string_opt(
        "requester_email",
        &current.requester_email,
        patch.requester_email.as_ref(),
    );
    let requester_name = ctx.resolve_string_opt(
        "requester_name",
        &current.requester_name,
        patch.requester_name.as_ref(),
    );

    let details = ctx.resolve_details(&current.details, patch.details.as_ref());

    if !ctx.conflicts.is_empty() {
        return Err(ctx.conflicts);
    }

    let merged = MergedTicketFields {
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
        field_diffs: ctx.field_diffs,
    };

    if ctx.version_matches {
        Ok(MergeOutcome::Applied(merged))
    } else {
        Ok(MergeOutcome::Merged(merged))
    }
}

struct MergeContext<'a> {
    version_matches: bool,
    previous: &'a Map<String, Value>,
    conflicts: Vec<FieldConflict>,
    field_diffs: Map<String, Value>,
}

impl<'a> MergeContext<'a> {
    fn resolve_string(
        &mut self,
        field_name: &str,
        current_val: &String,
        patch_val: Option<&String>,
    ) -> String {
        let prev = self.previous.get(field_name).cloned();
        self.resolve_typed(field_name, current_val, patch_val, prev, |s| {
            Value::String(s.clone())
        })
    }

    fn resolve_string_opt(
        &mut self,
        field_name: &str,
        current_val: &Option<String>,
        patch_val: Option<&Option<String>>,
    ) -> Option<String> {
        let prev = self.previous.get(field_name).cloned();
        self.resolve_typed(field_name, current_val, patch_val, prev, opt_string_to_json)
    }

    fn resolve_uuid_opt(
        &mut self,
        field_name: &str,
        current_val: Option<Uuid>,
        patch_val: Option<&Option<Uuid>>,
    ) -> Option<Uuid> {
        let prev = normalize_uuid_prev(self.previous.get(field_name));
        self.resolve_typed(field_name, &current_val, patch_val, prev, opt_uuid_to_json)
    }

    fn resolve_typed<T, F>(
        &mut self,
        field_name: &str,
        current_val: &T,
        patch_val: Option<&T>,
        prev_val: Option<Value>,
        to_json: F,
    ) -> T
    where
        T: Clone + PartialEq,
        F: Fn(&T) -> Value,
    {
        let Some(next_val) = patch_val else {
            return current_val.clone();
        };

        let server_json = to_json(current_val);
        let client_json = to_json(next_val);
        self.resolve_json(field_name, server_json, client_json, prev_val)
            .map(|_| next_val.clone())
            .unwrap_or_else(|| current_val.clone())
    }

    fn resolve_details(
        &mut self,
        current_details: &Map<String, Value>,
        patch_details: Option<&Map<String, Value>>,
    ) -> Map<String, Value> {
        let mut merged = current_details.clone();
        let Some(patch_map) = patch_details else {
            return merged;
        };

        let prev_details = self.previous.get("details").and_then(parse_details_value);

        for (key, client_val) in patch_map {
            let server_val = current_details.get(key).cloned().unwrap_or(Value::Null);
            let prev_val = prev_details
                .as_ref()
                .map(|map| map.get(key).cloned().unwrap_or(Value::Null));
            let field_path = format!("details.{key}");

            if let Some(resolved) =
                self.resolve_json(&field_path, server_val, client_val.clone(), prev_val)
            {
                if resolved.is_null() {
                    merged.remove(key);
                } else {
                    merged.insert(key.clone(), resolved);
                }
            }
        }

        merged
    }

    /// Returns `Some(client_json)` when the client value should be applied, or `None` when
    /// the authoritative `server_json` is preserved (unchanged by client, converged, or conflicted).
    fn resolve_json(
        &mut self,
        field_name: &str,
        server_json: Value,
        client_json: Value,
        prev_val: Option<Value>,
    ) -> Option<Value> {
        if self.version_matches {
            if client_json != server_json {
                record_diff(
                    &mut self.field_diffs,
                    field_name,
                    server_json,
                    client_json.clone(),
                );
            }
            return Some(client_json);
        }

        match prev_val {
            Some(prev) if prev == client_json => None,
            Some(prev) if prev == server_json => {
                if client_json != server_json {
                    record_diff(
                        &mut self.field_diffs,
                        field_name,
                        server_json,
                        client_json.clone(),
                    );
                }
                Some(client_json)
            }
            _ if server_json == client_json => None,
            _ => {
                self.conflicts.push(FieldConflict {
                    field: field_name.to_string(),
                    server_value: server_json,
                    client_value: client_json,
                });
                None
            }
        }
    }
}

fn opt_string_to_json(val: &Option<String>) -> Value {
    match val {
        Some(s) => Value::String(s.clone()),
        None => Value::Null,
    }
}

fn opt_uuid_to_json(val: &Option<Uuid>) -> Value {
    match val {
        Some(u) => Value::String(u.to_string()),
        None => Value::Null,
    }
}

fn normalize_uuid_prev(val: Option<&Value>) -> Option<Value> {
    val.map(|v| match v {
        Value::String(s) => match Uuid::parse_str(s) {
            Ok(u) => Value::String(u.to_string()),
            Err(_) => v.clone(),
        },
        other => other.clone(),
    })
}

fn record_diff(
    field_diffs: &mut Map<String, Value>,
    field_name: &str,
    before: Value,
    after: Value,
) {
    let mut entry = Map::new();
    entry.insert("before".to_string(), before);
    entry.insert("after".to_string(), after);
    field_diffs.insert(field_name.to_string(), Value::Object(entry));
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn json_obj(val: Value) -> Map<String, Value> {
        val.as_object().expect("expected JSON object").clone()
    }

    fn base_snapshot(version: i32) -> TicketSnapshot {
        TicketSnapshot {
            version,
            title: "API 502 errors".to_string(),
            description: "Intermittent gateway failures".to_string(),
            status: "in_progress".to_string(),
            priority: "medium".to_string(),
            assignee_id: None,
            assignee_group_id: None,
            requester_id: Some(Uuid::nil()),
            requester_email: Some("ops@example.com".to_string()),
            requester_name: Some("Ops".to_string()),
            details: json_obj(json!({
                "severity": "sev2",
                "affected_service": "gateway"
            })),
        }
    }

    #[test]
    fn applies_patch_directly_when_version_matches_and_computes_diffs() {
        let current = base_snapshot(1);
        let patch = TicketPatch {
            priority: Some("high".to_string()),
            details: Some(json_obj(json!({
                "severity": "sev1",
                "affected_service": null,
                "impact": "checkout blocked"
            }))),
            ..Default::default()
        };
        let previous = Map::new();

        let outcome = resolve_ticket_patch(&current, 1, &patch, &previous).unwrap();
        let MergeOutcome::Applied(merged) = outcome else {
            panic!("expected MergeOutcome::Applied");
        };

        assert_eq!(merged.priority, "high");
        assert_eq!(merged.details.get("severity"), Some(&json!("sev1")));
        assert_eq!(
            merged.details.get("impact"),
            Some(&json!("checkout blocked"))
        );
        assert!(!merged.details.contains_key("affected_service"));
        assert_eq!(
            merged.field_diffs.get("priority"),
            Some(&json!({"before": "medium", "after": "high"}))
        );
        assert_eq!(
            merged.field_diffs.get("details.severity"),
            Some(&json!({"before": "sev2", "after": "sev1"}))
        );
        assert_eq!(
            merged.field_diffs.get("details.affected_service"),
            Some(&json!({"before": "gateway", "after": null}))
        );
        assert_eq!(
            merged.field_diffs.get("details.impact"),
            Some(&json!({"before": null, "after": "checkout blocked"}))
        );
    }

    #[test]
    fn auto_merges_disjoint_top_level_and_details_key_when_version_mismatches() {
        let mut current = base_snapshot(2);
        current.priority = "high".to_string(); // Server moved priority medium -> high at v2

        let patch = TicketPatch {
            details: Some(json_obj(json!({ "severity": "sev1" }))),
            ..Default::default()
        };
        let previous = json_obj(json!({
            "details": {
                "severity": "sev2",
                "affected_service": "gateway"
            }
        }));

        let outcome = resolve_ticket_patch(&current, 1, &patch, &previous).unwrap();
        let MergeOutcome::Merged(merged) = outcome else {
            panic!("expected MergeOutcome::Merged");
        };

        assert_eq!(merged.priority, "high");
        assert_eq!(merged.details.get("severity"), Some(&json!("sev1")));
        assert_eq!(
            merged.details.get("affected_service"),
            Some(&json!("gateway"))
        );
        assert_eq!(merged.field_diffs.len(), 1);
        assert_eq!(
            merged.field_diffs.get("details.severity"),
            Some(&json!({"before": "sev2", "after": "sev1"}))
        );
    }

    #[test]
    fn auto_merges_disjoint_keys_inside_details_with_object_or_powersync_json_string_previous() {
        // Server changed details.affected_service from "gateway" -> "billing" at v2
        let mut current = base_snapshot(2);
        current
            .details
            .insert("affected_service".to_string(), json!("billing"));

        // Case A: Partial patch with previous["details"] as JSON object
        let partial_patch = TicketPatch {
            details: Some(json_obj(json!({ "severity": "sev1" }))),
            ..Default::default()
        };
        let prev_obj = json_obj(json!({
            "details": {
                "severity": "sev2",
                "affected_service": "gateway"
            }
        }));
        let merged_a = resolve_ticket_patch(&current, 1, &partial_patch, &prev_obj)
            .unwrap()
            .into_fields();
        assert_eq!(merged_a.details.get("severity"), Some(&json!("sev1")));
        assert_eq!(
            merged_a.details.get("affected_service"),
            Some(&json!("billing"))
        );

        // Case B: Full-column patch from PowerSync SQLite where previous["details"] is a JSON string
        // and unchanged key "affected_service" still has its old value "gateway" in patch.details
        let full_patch = TicketPatch {
            details: Some(json_obj(json!({
                "severity": "sev1",
                "affected_service": "gateway"
            }))),
            ..Default::default()
        };
        let prev_str = json_obj(json!({
            "details": "{\"severity\":\"sev2\",\"affected_service\":\"gateway\"}"
        }));
        let merged_b = resolve_ticket_patch(&current, 1, &full_patch, &prev_str)
            .unwrap()
            .into_fields();
        assert_eq!(merged_b.details.get("severity"), Some(&json!("sev1")));
        assert_eq!(
            merged_b.details.get("affected_service"),
            Some(&json!("billing"))
        );
        assert_eq!(merged_b.field_diffs.len(), 1);
        assert_eq!(
            merged_b.field_diffs.get("details.severity"),
            Some(&json!({"before": "sev2", "after": "sev1"}))
        );
    }

    #[test]
    fn returns_conflict_on_same_key_collision_inside_details() {
        let mut current = base_snapshot(2);
        current
            .details
            .insert("severity".to_string(), json!("sev3"));

        let patch = TicketPatch {
            details: Some(json_obj(json!({ "severity": "sev1" }))),
            ..Default::default()
        };
        let previous = json_obj(json!({
            "details": "{\"severity\":\"sev2\"}"
        }));

        let conflicts = resolve_ticket_patch(&current, 1, &patch, &previous).unwrap_err();
        assert_eq!(
            conflicts,
            vec![FieldConflict {
                field: "details.severity".to_string(),
                server_value: json!("sev3"),
                client_value: json!("sev1"),
            }]
        );
    }

    #[test]
    fn returns_conflicts_on_top_level_and_multiple_colliding_fields() {
        let mut current = base_snapshot(2);
        current.status = "mitigated".to_string();
        current
            .details
            .insert("severity".to_string(), json!("sev3"));

        let patch = TicketPatch {
            status: Some("resolved".to_string()),
            details: Some(json_obj(json!({ "severity": "sev1" }))),
            ..Default::default()
        };
        let previous = json_obj(json!({
            "status": "in_progress",
            "details": { "severity": "sev2" }
        }));

        let conflicts = resolve_ticket_patch(&current, 1, &patch, &previous).unwrap_err();
        assert_eq!(
            conflicts,
            vec![
                FieldConflict {
                    field: "status".to_string(),
                    server_value: json!("mitigated"),
                    client_value: json!("resolved"),
                },
                FieldConflict {
                    field: "details.severity".to_string(),
                    server_value: json!("sev3"),
                    client_value: json!("sev1"),
                },
            ]
        );
    }

    #[test]
    fn merges_and_conflicts_on_nullable_top_level_fields() {
        let alice = Uuid::now_v7();
        let bob = Uuid::now_v7();

        let mut current = base_snapshot(2);
        current.title = "Updated title".to_string();

        // Client clears requester_name and sets assignee_id to alice from stale v1
        let patch = TicketPatch {
            assignee_id: Some(Some(alice)),
            requester_name: Some(None),
            ..Default::default()
        };
        let previous = json_obj(json!({
            "assignee_id": null,
            "requester_name": "Ops"
        }));

        let merged = resolve_ticket_patch(&current, 1, &patch, &previous)
            .unwrap()
            .into_fields();
        assert_eq!(merged.title, "Updated title");
        assert_eq!(merged.assignee_id, Some(alice));
        assert_eq!(merged.requester_name, None);
        assert_eq!(
            merged.field_diffs.get("assignee_id"),
            Some(&json!({"before": null, "after": alice.to_string()}))
        );
        assert_eq!(
            merged.field_diffs.get("requester_name"),
            Some(&json!({"before": "Ops", "after": null}))
        );

        // Collision when server already assigned bob
        current.assignee_id = Some(bob);
        let conflicts = resolve_ticket_patch(&current, 1, &patch, &previous).unwrap_err();
        assert_eq!(
            conflicts,
            vec![FieldConflict {
                field: "assignee_id".to_string(),
                server_value: json!(bob.to_string()),
                client_value: json!(alice.to_string()),
            }]
        );
    }

    #[test]
    fn converges_without_conflict_when_server_and_client_made_same_edit() {
        let mut current = base_snapshot(2);
        current
            .details
            .insert("severity".to_string(), json!("sev1"));

        let patch = TicketPatch {
            details: Some(json_obj(json!({ "severity": "sev1" }))),
            ..Default::default()
        };
        let previous = json_obj(json!({
            "details": { "severity": "sev2" }
        }));

        let merged = resolve_ticket_patch(&current, 1, &patch, &previous)
            .unwrap()
            .into_fields();
        assert_eq!(merged.details.get("severity"), Some(&json!("sev1")));
        assert!(merged.field_diffs.is_empty());
    }

    #[test]
    fn merges_description_and_requester_fields_disjointly() {
        let new_req = Uuid::now_v7();
        let mut current = base_snapshot(2);
        current.title = "Updated on server".to_string();

        let patch = TicketPatch {
            description: Some("Updated description".to_string()),
            requester_id: Some(Some(new_req)),
            requester_email: Some(Some("new@example.com".to_string())),
            ..Default::default()
        };
        let previous = json_obj(json!({
            "description": "Intermittent gateway failures",
            "requester_id": Uuid::nil().to_string(),
            "requester_email": "ops@example.com"
        }));

        let outcome = resolve_ticket_patch(&current, 1, &patch, &previous).unwrap();
        let merged = outcome.fields();
        assert_eq!(merged.title, "Updated on server");
        assert_eq!(merged.description, "Updated description");
        assert_eq!(merged.requester_id, Some(new_req));
        assert_eq!(merged.requester_email.as_deref(), Some("new@example.com"));
        assert_eq!(
            merged.field_diffs.get("description"),
            Some(
                &json!({"before": "Intermittent gateway failures", "after": "Updated description"})
            )
        );
        assert_eq!(
            merged.field_diffs.get("requester_id"),
            Some(&json!({"before": Uuid::nil().to_string(), "after": new_req.to_string()}))
        );
        assert_eq!(
            merged.field_diffs.get("requester_email"),
            Some(&json!({"before": "ops@example.com", "after": "new@example.com"}))
        );
    }

    #[test]
    fn rejects_stale_patch_when_previous_baseline_is_missing() {
        let mut current = base_snapshot(2);
        current.status = "mitigated".to_string();

        let patch = TicketPatch {
            status: Some("resolved".to_string()),
            details: Some(json_obj(json!({ "severity": "sev1" }))),
            ..Default::default()
        };
        let empty_previous = Map::new();

        let conflicts = resolve_ticket_patch(&current, 1, &patch, &empty_previous).unwrap_err();
        assert_eq!(
            conflicts,
            vec![
                FieldConflict {
                    field: "status".to_string(),
                    server_value: json!("mitigated"),
                    client_value: json!("resolved"),
                },
                FieldConflict {
                    field: "details.severity".to_string(),
                    server_value: json!("sev2"),
                    client_value: json!("sev1"),
                },
            ]
        );
    }
}
