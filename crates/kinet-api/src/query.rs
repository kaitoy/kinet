//! Reusable `a2flow`-style collection query parameter parsing (`limit`, `offset`, `s`, `q`, `field`).

use std::collections::HashSet;

use serde::Deserialize;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::error::ApiError;

/// Default page size for list endpoints following `a2flow` conventions.
pub const DEFAULT_LIST_LIMIT: i64 = 20;

/// Maximum page size allowed for list endpoints (`1..=1000`).
pub const MAX_LIST_LIMIT: i64 = 1000;

/// Maximum number of distinct `field` JSONB key filters allowed per request.
pub const MAX_FIELD_FILTERS: usize = 20;

/// Maximum number of UUIDs accepted in a single batch `resolve-names` request.
pub const MAX_RESOLVE_NAME_IDS: usize = 1000;

/// Request body for batch ID-to-label resolution endpoints (`POST /api/v1/*/resolve-names`).
#[derive(Debug, Clone, Deserialize, ToSchema)]
pub struct ResolveIdsRequest {
    /// Entity UUIDs to resolve (at most 1000; duplicates are ignored).
    pub ids: Vec<Uuid>,
}

/// Validate and deduplicate a batch of UUIDs for `resolve-names` endpoints.
pub fn validate_resolve_ids(ids: &[Uuid]) -> Result<Vec<Uuid>, ApiError> {
    if ids.len() > MAX_RESOLVE_NAME_IDS {
        return Err(ApiError::Validation(format!(
            "at most {MAX_RESOLVE_NAME_IDS} ids may be resolved per request"
        )));
    }
    let mut seen = HashSet::with_capacity(ids.len());
    let mut unique = Vec::with_capacity(ids.len());
    for &id in ids {
        if seen.insert(id) {
            unique.push(id);
        }
    }
    Ok(unique)
}

/// Supported comparison operators in repeatable `q=field:op:value` filters.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FilterOp {
    /// Exact equality (`=`).
    Eq,
    /// Inequality (`<>`).
    Ne,
    /// Strictly less than (`<`).
    Lt,
    /// Less than or equal (`<=`).
    Lte,
    /// Strictly greater than (`>`).
    Gt,
    /// Greater than or equal (`>=`).
    Gte,
    /// Case-insensitive substring match (`ILIKE`).
    Like,
    /// Comma-separated set membership (`IN` / `ANY`).
    In,
}

/// Single parsed filter instruction extracted from a `q=field:op:value` query parameter.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FilterSpec {
    /// Field name as supplied by the client (`snake_case` or `camelCase`).
    pub field: String,
    /// Parsed comparison operator.
    pub op: FilterOp,
    /// Raw filter value string to be coerced against the target column type.
    pub value: String,
}

/// Single parsed sort directive extracted from the comma-separated `s` query parameter.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SortSpec {
    /// Field name as supplied by the client (`snake_case` or `camelCase`).
    pub field: String,
    /// `true` when prefixed with `-` for descending order.
    pub descending: bool,
}

/// Parsed collection query parameters (`limit`, `offset`, `s`, `q`, `field`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListQuery {
    /// Effective page size (`1..=1000`, default `20`).
    pub limit: i64,
    /// Effective zero-based offset (`>= 0`, default `0`).
    pub offset: i64,
    /// Ordered sort directives from `s`.
    pub sort: Vec<SortSpec>,
    /// Repeatable `field:op:value` filters from `q`.
    pub filters: Vec<FilterSpec>,
    /// Deduplicated repeatable `field` keys for JSONB presence filtering.
    pub fields: Vec<String>,
}

/// Parse a raw HTTP query string into a validated [`ListQuery`].
pub fn parse_list_query(raw_query: Option<&str>) -> Result<ListQuery, ApiError> {
    let mut limit: Option<i64> = None;
    let mut offset: Option<i64> = None;
    let mut sort = Vec::new();
    let mut filters = Vec::new();
    let mut fields = Vec::new();

    if let Some(raw) = raw_query {
        for pair in raw.split('&') {
            if pair.is_empty() {
                continue;
            }
            let (raw_key, raw_val) = match pair.split_once('=') {
                Some((k, v)) => (k, v),
                None => (pair, ""),
            };
            let key = percent_decode_form(raw_key)?;
            let val = percent_decode_form(raw_val)?;

            match key.as_str() {
                "limit" => {
                    let trimmed = val.trim();
                    if !trimmed.is_empty() {
                        let parsed = trimmed.parse::<i64>().map_err(|_| {
                            ApiError::Validation("limit must be an integer".to_string())
                        })?;
                        if !(1..=MAX_LIST_LIMIT).contains(&parsed) {
                            return Err(ApiError::Validation(format!(
                                "limit must be between 1 and {MAX_LIST_LIMIT}"
                            )));
                        }
                        limit = Some(parsed);
                    }
                }
                "offset" => {
                    let trimmed = val.trim();
                    if !trimmed.is_empty() {
                        let parsed = trimmed.parse::<i64>().map_err(|_| {
                            ApiError::Validation("offset must be an integer".to_string())
                        })?;
                        if parsed < 0 {
                            return Err(ApiError::Validation(
                                "offset must be a non-negative integer".to_string(),
                            ));
                        }
                        offset = Some(parsed);
                    }
                }
                "s" => {
                    for token in val.split(',') {
                        let name = token.trim();
                        if name.is_empty() {
                            continue;
                        }
                        let (descending, field) = match name.strip_prefix('-') {
                            Some(rest) => (true, rest.trim()),
                            None => (false, name),
                        };
                        if field.is_empty() {
                            return Err(ApiError::Validation(
                                "sort field name must not be empty".to_string(),
                            ));
                        }
                        sort.push(SortSpec {
                            field: field.to_string(),
                            descending,
                        });
                    }
                }
                "q" => {
                    let trimmed = val.trim();
                    if trimmed.is_empty() {
                        continue;
                    }
                    filters.push(parse_filter_term(trimmed)?);
                }
                "field" => {
                    let trimmed = val.trim();
                    if trimmed.is_empty() {
                        continue;
                    }
                    if !fields.iter().any(|existing| existing == trimmed) {
                        fields.push(trimmed.to_string());
                        if fields.len() > MAX_FIELD_FILTERS {
                            return Err(ApiError::Validation(format!(
                                "at most {MAX_FIELD_FILTERS} field filters are allowed"
                            )));
                        }
                    }
                }
                other => {
                    return Err(ApiError::Validation(format!(
                        "unknown query parameter '{other}'"
                    )));
                }
            }
        }
    }

    Ok(ListQuery {
        limit: limit.unwrap_or(DEFAULT_LIST_LIMIT),
        offset: offset.unwrap_or(0),
        sort,
        filters,
        fields,
    })
}

fn parse_filter_term(term: &str) -> Result<FilterSpec, ApiError> {
    let mut parts = term.splitn(3, ':');
    let field = parts.next().unwrap_or("").trim();
    let op_raw = parts.next().map(str::trim);
    let value = parts.next();

    let (Some(op_str), Some(val)) = (op_raw, value) else {
        return Err(ApiError::Validation(format!(
            "invalid filter '{term}'; expected 'field:op:value'"
        )));
    };
    if field.is_empty() {
        return Err(ApiError::Validation(format!(
            "invalid filter '{term}'; field name must not be empty"
        )));
    }
    let op = match op_str {
        "eq" => FilterOp::Eq,
        "ne" => FilterOp::Ne,
        "lt" => FilterOp::Lt,
        "lte" => FilterOp::Lte,
        "gt" => FilterOp::Gt,
        "gte" => FilterOp::Gte,
        "like" => FilterOp::Like,
        "in" => FilterOp::In,
        other => {
            return Err(ApiError::Validation(format!(
                "unknown operator '{other}' in filter '{term}'"
            )));
        }
    };

    Ok(FilterSpec {
        field: field.to_string(),
        op,
        value: val.to_string(),
    })
}

fn percent_decode_form(input: &str) -> Result<String, ApiError> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut idx = 0;
    while idx < bytes.len() {
        match bytes[idx] {
            b'+' => {
                out.push(b' ');
                idx += 1;
            }
            b'%' => {
                if idx + 2 >= bytes.len() {
                    return Err(ApiError::Validation(
                        "malformed percent-encoding in query string".to_string(),
                    ));
                }
                let hi = decode_hex(bytes[idx + 1]).ok_or_else(|| {
                    ApiError::Validation("malformed percent-encoding in query string".to_string())
                })?;
                let lo = decode_hex(bytes[idx + 2]).ok_or_else(|| {
                    ApiError::Validation("malformed percent-encoding in query string".to_string())
                })?;
                out.push((hi << 4) | lo);
                idx += 3;
            }
            byte => {
                out.push(byte);
                idx += 1;
            }
        }
    }
    String::from_utf8(out)
        .map_err(|_| ApiError::Validation("invalid UTF-8 in query string".to_string()))
}

fn decode_hex(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_when_query_is_absent_or_empty() {
        let q = parse_list_query(None).expect("empty query");
        assert_eq!(q.limit, DEFAULT_LIST_LIMIT);
        assert_eq!(q.offset, 0);
        assert!(q.sort.is_empty());
        assert!(q.filters.is_empty());
        assert!(q.fields.is_empty());

        let q2 = parse_list_query(Some("")).expect("blank query");
        assert_eq!(q2, q);
    }

    #[test]
    fn parses_pagination_sort_repeated_q_with_encoded_colons_and_deduped_fields() {
        let raw = "limit=50&offset=10&s=-created_at,action&q=created_at:gte:2026-12-01T10%3A00%3A00Z&q=action:in:created,status_changed&q=actor_display_name:like:Alice+Ops&field=status&field=details.severity&field=status";
        let q = parse_list_query(Some(raw)).expect("valid query");
        assert_eq!(q.limit, 50);
        assert_eq!(q.offset, 10);
        assert_eq!(
            q.sort,
            vec![
                SortSpec {
                    field: "created_at".to_string(),
                    descending: true,
                },
                SortSpec {
                    field: "action".to_string(),
                    descending: false,
                },
            ]
        );
        assert_eq!(
            q.filters,
            vec![
                FilterSpec {
                    field: "created_at".to_string(),
                    op: FilterOp::Gte,
                    value: "2026-12-01T10:00:00Z".to_string(),
                },
                FilterSpec {
                    field: "action".to_string(),
                    op: FilterOp::In,
                    value: "created,status_changed".to_string(),
                },
                FilterSpec {
                    field: "actor_display_name".to_string(),
                    op: FilterOp::Like,
                    value: "Alice Ops".to_string(),
                },
            ]
        );
        assert_eq!(
            q.fields,
            vec!["status".to_string(), "details.severity".to_string()]
        );
    }

    #[test]
    fn rejects_invalid_bounds_operators_syntax_and_unknown_params() {
        for bad in [
            "limit=0",
            "limit=1001",
            "limit=abc",
            "offset=-1",
            "offset=nope",
            "q=action:eq",
            "q=:eq:created",
            "q=action:regex:created",
            "unknown_param=1",
            "q=action:eq:%ZZ",
        ] {
            assert!(
                matches!(parse_list_query(Some(bad)), Err(ApiError::Validation(_))),
                "expected validation error for '{bad}'"
            );
        }

        let too_many_fields = (0..=MAX_FIELD_FILTERS)
            .map(|i| format!("field=f{i}"))
            .collect::<Vec<_>>()
            .join("&");
        assert!(matches!(
            parse_list_query(Some(&too_many_fields)),
            Err(ApiError::Validation(_))
        ));
    }
}
