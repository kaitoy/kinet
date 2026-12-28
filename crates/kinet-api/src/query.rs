//! Shared paging, filtering and sorting of list endpoints (`limit`, `offset`, `s`, `q`, `field`).
//!
//! A list endpoint declares its fields as [`ListColumn`]s and answers with [`fetch_page`].

use std::collections::HashSet;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::postgres::PgRow;
use sqlx::{FromRow, PgPool, Postgres, QueryBuilder};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::error::ApiError;
use crate::tickets::search::escape_ilike_pattern;

/// Default page size for list endpoints following `a2flow` conventions.
pub const DEFAULT_LIST_LIMIT: i64 = 20;

/// Maximum page size allowed for list endpoints (`1..=1000`).
pub const MAX_LIST_LIMIT: i64 = 1000;

/// Maximum page size allowed for endpoints returning free-text ticket, comment, or audit log rows (`1..=100`).
pub const MAX_TEXT_LIST_LIMIT: i64 = 100;

/// Maximum number of `q` filter terms allowed per list request.
pub const MAX_QUERY_FILTERS: usize = 20;

/// Maximum number of `s` sort fields allowed per list request.
pub const MAX_SORT_TERMS: usize = 10;

/// Maximum length in Unicode scalar values allowed for a `like` filter pattern value.
pub const MAX_LIKE_PATTERN_CHARS: usize = 200;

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

impl FilterOp {
    const fn as_str(self) -> &'static str {
        match self {
            Self::Eq => "eq",
            Self::Ne => "ne",
            Self::Lt => "lt",
            Self::Lte => "lte",
            Self::Gt => "gt",
            Self::Gte => "gte",
            Self::Like => "like",
            Self::In => "in",
        }
    }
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

/// Parse a raw HTTP query string into a validated [`ListQuery`] with the standard [`MAX_LIST_LIMIT`] cap.
pub fn parse_list_query(raw_query: Option<&str>) -> Result<ListQuery, ApiError> {
    parse_list_query_with_max_limit(raw_query, MAX_LIST_LIMIT)
}

/// Parse a raw HTTP query string into a validated [`ListQuery`], capping `limit` at `max_limit`.
pub fn parse_list_query_with_max_limit(
    raw_query: Option<&str>,
    max_limit: i64,
) -> Result<ListQuery, ApiError> {
    let effective_max_limit = max_limit.clamp(1, MAX_LIST_LIMIT);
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
                        if !(1..=effective_max_limit).contains(&parsed) {
                            return Err(ApiError::Validation(format!(
                                "limit must be between 1 and {effective_max_limit}"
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
                    sort.extend(parse_sort(&val)?);
                    if sort.len() > MAX_SORT_TERMS {
                        return Err(ApiError::Validation(format!(
                            "at most {MAX_SORT_TERMS} sort fields are allowed"
                        )));
                    }
                }
                "q" => {
                    let trimmed = val.trim();
                    if trimmed.is_empty() {
                        continue;
                    }
                    if filters.len() >= MAX_QUERY_FILTERS {
                        return Err(ApiError::Validation(format!(
                            "at most {MAX_QUERY_FILTERS} query filters are allowed"
                        )));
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
        limit: limit.unwrap_or(DEFAULT_LIST_LIMIT.min(effective_max_limit)),
        offset: offset.unwrap_or(0),
        sort,
        filters,
        fields,
    })
}

/// One page of a list, returned by every list endpoint.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct Page<T> {
    pub items: Vec<T>,
    /// Number of rows matching the filters, over all pages.
    pub total: i64,
    pub limit: i64,
    pub offset: i64,
}

impl<T> Page<T> {
    /// Convert the items, keeping the page position.
    pub fn try_map<U, E>(self, convert: impl FnMut(T) -> Result<U, E>) -> Result<Page<U>, E> {
        Ok(Page {
            items: self
                .items
                .into_iter()
                .map(convert)
                .collect::<Result<_, E>>()?,
            total: self.total,
            limit: self.limit,
            offset: self.offset,
        })
    }
}

/// Query parameters of a list endpoint, for the OpenAPI document only: handlers pass the raw query
/// to [`fetch_page`].
#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct PageParams {
    /// Page size (`1..=1000`, defaults to `20`).
    pub limit: Option<i64>,
    /// Number of matching records to skip (`>= 0`, defaults to `0`).
    pub offset: Option<i64>,
    /// Comma-separated sort fields; prefix `-` for descending.
    pub s: Option<String>,
    /// Repeatable `field:op:value` filters, all of which must match. Operators: `eq`, `ne`, `lt`,
    /// `lte`, `gt`, `gte`, `like` (case-insensitive substring) and `in` (comma-separated).
    pub q: Option<Vec<String>>,
}

/// Type of a [`ListColumn`], which decides its operators and how filter values are parsed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColumnKind {
    /// Case-sensitive `eq`, `ne` and `in`, and case-insensitive `like`.
    Text,
    /// Text limited to the given values: `eq`, `ne`, `in`.
    Enum(&'static [&'static str]),
    /// `eq`, `ne`, `in`.
    Uuid,
    /// `eq`, `ne`.
    Bool,
    /// Every operator but `like`.
    Int,
    /// Every operator but `like`, on RFC 3339 values.
    Timestamp,
}

/// Field of a list endpoint that clients can filter and sort by.
#[derive(Debug, Clone, Copy)]
pub struct ListColumn {
    name: &'static str,
    expr: &'static str,
    kind: ColumnKind,
    sort_expr: Option<&'static str>,
}

impl ListColumn {
    /// Expose the SQL expression `expr` as the `snake_case` field `name`.
    pub const fn new(name: &'static str, expr: &'static str, kind: ColumnKind) -> Self {
        Self {
            name,
            expr,
            kind,
            sort_expr: None,
        }
    }

    /// Sort by `expr` instead, for example to ignore case.
    pub const fn sorted_by(self, expr: &'static str) -> Self {
        Self {
            sort_expr: Some(expr),
            ..self
        }
    }
}

fn find_column<'c>(columns: &'c [ListColumn], name: &str) -> Result<&'c ListColumn, ApiError> {
    columns
        .iter()
        .find(|column| column.name == name)
        .ok_or_else(|| ApiError::Validation(format!("unknown field '{name}'")))
}

/// Reject the `field` parameter, which only the ticket audit log supports.
pub(crate) fn reject_fields(query: &ListQuery) -> Result<(), ApiError> {
    if query.fields.is_empty() {
        Ok(())
    } else {
        Err(ApiError::Validation(
            "unsupported query parameter 'field'".to_string(),
        ))
    }
}

/// Error for an operator that the filtered field does not support.
pub(crate) fn unsupported_operator(spec: &FilterSpec) -> ApiError {
    ApiError::Validation(format!(
        "operator '{}' is not supported for field '{}'",
        spec.op.as_str(),
        spec.field
    ))
}

/// Append ` AND …` for each filter to a query that already has a `WHERE` clause.
pub(crate) fn push_filters(
    qb: &mut QueryBuilder<'_, Postgres>,
    columns: &[ListColumn],
    filters: &[FilterSpec],
) -> Result<(), ApiError> {
    for spec in filters {
        let column = find_column(columns, &spec.field)?;
        match column.kind {
            ColumnKind::Text if spec.op == FilterOp::Like => {
                qb.push(" AND ").push(column.expr).push(" ILIKE ");
                qb.push_bind(escape_ilike_pattern(&spec.value));
                qb.push(r" ESCAPE '\'");
            }
            ColumnKind::Text => {
                push_comparison(qb, column, spec, false, |raw| Some(raw.to_string()))?
            }
            ColumnKind::Enum(values) => push_comparison(qb, column, spec, false, |raw| {
                values.contains(&raw).then(|| raw.to_string())
            })?,
            ColumnKind::Uuid => {
                push_comparison(qb, column, spec, false, |raw| Uuid::parse_str(raw).ok())?
            }
            ColumnKind::Bool if spec.op == FilterOp::In => return Err(unsupported_operator(spec)),
            ColumnKind::Bool => {
                push_comparison(qb, column, spec, false, |raw| raw.parse::<bool>().ok())?
            }
            ColumnKind::Int => {
                push_comparison(qb, column, spec, true, |raw| raw.parse::<i64>().ok())?
            }
            ColumnKind::Timestamp => push_comparison(qb, column, spec, true, |raw| {
                DateTime::parse_from_rfc3339(raw)
                    .ok()
                    .map(|value| value.with_timezone(&Utc))
            })?,
        }
    }
    Ok(())
}

fn push_comparison<T>(
    qb: &mut QueryBuilder<'_, Postgres>,
    column: &ListColumn,
    spec: &FilterSpec,
    ordered: bool,
    parse: impl Fn(&str) -> Option<T>,
) -> Result<(), ApiError>
where
    T: sqlx::Type<Postgres>
        + sqlx::postgres::PgHasArrayType
        + for<'q> sqlx::Encode<'q, Postgres>
        + Send
        + 'static,
{
    let parse = |raw: &str| {
        let raw = raw.trim();
        parse(raw).ok_or_else(|| {
            ApiError::Validation(format!("invalid value '{raw}' for field '{}'", spec.field))
        })
    };
    let operator = match spec.op {
        FilterOp::Eq => " = ",
        // Rows without a value differ from any value too.
        FilterOp::Ne => " IS DISTINCT FROM ",
        FilterOp::Lt if ordered => " < ",
        FilterOp::Lte if ordered => " <= ",
        FilterOp::Gt if ordered => " > ",
        FilterOp::Gte if ordered => " >= ",
        FilterOp::In => {
            let values = spec
                .value
                .split(',')
                .map(parse)
                .collect::<Result<Vec<T>, _>>()?;
            qb.push(" AND ").push(column.expr).push(" = ANY(");
            qb.push_bind(values).push(")");
            return Ok(());
        }
        _ => return Err(unsupported_operator(spec)),
    };
    let value = parse(&spec.value)?;
    qb.push(" AND ").push(column.expr).push(operator);
    qb.push_bind(value);
    Ok(())
}

/// Append `ORDER BY` for `sort`, ending with `id` so that rows never move between pages.
fn push_order(
    qb: &mut QueryBuilder<'_, Postgres>,
    columns: &[ListColumn],
    sort: &[SortSpec],
) -> Result<(), ApiError> {
    let direction = |descending| if descending { " DESC" } else { " ASC" };
    qb.push(" ORDER BY ");
    for (idx, spec) in sort.iter().enumerate() {
        let column = find_column(columns, &spec.field)?;
        if idx > 0 {
            qb.push(", ");
        }
        qb.push(column.sort_expr.unwrap_or(column.expr));
        qb.push(direction(spec.descending));
    }
    if !sort.iter().any(|spec| spec.field == "id") {
        qb.push(", ").push(find_column(columns, "id")?.expr);
        qb.push(direction(sort.last().is_some_and(|spec| spec.descending)));
    }
    Ok(())
}

fn parse_sort(raw: &str) -> Result<Vec<SortSpec>, ApiError> {
    let mut sort = Vec::new();
    for token in raw.split(',') {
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
    Ok(sort)
}

/// Answer a list endpoint: filter, sort and page the rows that `push_from` selects.
///
/// `select` is the column list, and `push_from` appends ` FROM … WHERE …`, including the tenant
/// condition. `columns` must have an `id` field. `default_sort` has the format of `s` and applies
/// when the client sends none.
pub async fn fetch_page<T>(
    pool: &PgPool,
    raw_query: Option<&str>,
    columns: &[ListColumn],
    default_sort: &str,
    select: &str,
    push_from: impl Fn(&mut QueryBuilder<'_, Postgres>),
) -> Result<Page<T>, ApiError>
where
    T: for<'r> FromRow<'r, PgRow> + Send + Unpin,
{
    fetch_page_with_max_limit(
        pool,
        raw_query,
        MAX_LIST_LIMIT,
        columns,
        default_sort,
        select,
        push_from,
    )
    .await
}

/// Like [`fetch_page`], capping the caller's `limit` parameter at `max_limit`.
pub async fn fetch_page_with_max_limit<T>(
    pool: &PgPool,
    raw_query: Option<&str>,
    max_limit: i64,
    columns: &[ListColumn],
    default_sort: &str,
    select: &str,
    push_from: impl Fn(&mut QueryBuilder<'_, Postgres>),
) -> Result<Page<T>, ApiError>
where
    T: for<'r> FromRow<'r, PgRow> + Send + Unpin,
{
    let query = parse_list_query_with_max_limit(raw_query, max_limit)?;
    reject_fields(&query)?;
    let sort = if query.sort.is_empty() {
        parse_sort(default_sort)?
    } else {
        query.sort
    };

    let mut rows = QueryBuilder::<Postgres>::new("SELECT ");
    rows.push(select);
    push_from(&mut rows);
    push_filters(&mut rows, columns, &query.filters)?;
    push_order(&mut rows, columns, &sort)?;
    rows.push(" LIMIT ").push_bind(query.limit);
    rows.push(" OFFSET ").push_bind(query.offset);

    let items: Vec<T> = rows.build_query_as().fetch_all(pool).await?;

    let loaded = items.len() as i64;
    // A page that is not full ends the list, unless it is empty because `offset` is past the end.
    let total = if loaded < query.limit && (loaded > 0 || query.offset == 0) {
        query.offset + loaded
    } else {
        let mut count = QueryBuilder::<Postgres>::new("SELECT COUNT(*)");
        push_from(&mut count);
        push_filters(&mut count, columns, &query.filters)?;
        count.build_query_scalar().fetch_one(pool).await?
    };

    Ok(Page {
        total,
        items,
        limit: query.limit,
        offset: query.offset,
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

    if op == FilterOp::Like && val.chars().count() > MAX_LIKE_PATTERN_CHARS {
        return Err(ApiError::Validation(format!(
            "'like' filter value for field '{field}' must be at most {MAX_LIKE_PATTERN_CHARS} characters"
        )));
    }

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
    if out.contains(&0) {
        // PostgreSQL text cannot hold it.
        return Err(ApiError::Validation(
            "query string must not contain NUL characters".to_string(),
        ));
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
            "q=action:eq:a%00b",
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

        let too_many_q = (0..=MAX_QUERY_FILTERS)
            .map(|i| format!("q=title:like:term{i}"))
            .collect::<Vec<_>>()
            .join("&");
        assert!(matches!(
            parse_list_query(Some(&too_many_q)),
            Err(ApiError::Validation(_))
        ));

        let max_q = (0..MAX_QUERY_FILTERS)
            .map(|i| format!("q=title:like:term{i}"))
            .collect::<Vec<_>>()
            .join("&");
        assert_eq!(
            parse_list_query(Some(&max_q)).unwrap().filters.len(),
            MAX_QUERY_FILTERS
        );

        let too_many_s = format!(
            "s={}",
            (0..=MAX_SORT_TERMS)
                .map(|i| format!("f{i}"))
                .collect::<Vec<_>>()
                .join(",")
        );
        assert!(matches!(
            parse_list_query(Some(&too_many_s)),
            Err(ApiError::Validation(_))
        ));

        let long_like = format!("q=title:like:{}", "a".repeat(MAX_LIKE_PATTERN_CHARS + 1));
        assert!(matches!(
            parse_list_query(Some(&long_like)),
            Err(ApiError::Validation(_))
        ));
        let exact_like = format!("q=title:like:{}", "あ".repeat(MAX_LIKE_PATTERN_CHARS));
        assert_eq!(
            parse_list_query(Some(&exact_like)).unwrap().filters.len(),
            1
        );

        assert!(matches!(
            parse_list_query_with_max_limit(Some("limit=101"), MAX_TEXT_LIST_LIMIT),
            Err(ApiError::Validation(_))
        ));
        assert_eq!(
            parse_list_query_with_max_limit(Some("limit=100"), MAX_TEXT_LIST_LIMIT)
                .unwrap()
                .limit,
            100
        );
    }

    const COLUMNS: &[ListColumn] = &[
        ListColumn::new("id", "g.id", ColumnKind::Uuid),
        ListColumn::new("name", "g.name", ColumnKind::Text).sorted_by("lower(g.name)"),
        ListColumn::new("is_active", "g.is_active", ColumnKind::Bool),
        ListColumn::new("role", "g.role", ColumnKind::Enum(&["admin", "operator"])),
        ListColumn::new("count", "g.count", ColumnKind::Int),
        ListColumn::new("created_at", "g.created_at", ColumnKind::Timestamp),
    ];

    fn build_sql(raw: &str) -> Result<String, ApiError> {
        let query = parse_list_query(Some(raw))?;
        reject_fields(&query)?;
        let mut qb = QueryBuilder::<Postgres>::new("");
        push_filters(&mut qb, COLUMNS, &query.filters)?;
        if !query.sort.is_empty() {
            push_order(&mut qb, COLUMNS, &query.sort)?;
        }
        Ok(qb.sql().to_string())
    }

    #[test]
    fn order_appends_id_tie_breaker() {
        assert_eq!(
            build_sql("s=-name").unwrap(),
            " ORDER BY lower(g.name) DESC, g.id DESC"
        );
    }

    #[test]
    fn order_keeps_explicit_id() {
        assert_eq!(
            build_sql("s=-name,id").unwrap(),
            " ORDER BY lower(g.name) DESC, g.id ASC"
        );
    }

    #[test]
    fn filters_bind_values() {
        for (raw, expected) in [
            ("q=name:like:50%25_a", r" AND g.name ILIKE $1 ESCAPE '\'"),
            ("q=name:eq:a:b", " AND g.name = $1"),
            (
                "q=name:ne:x&q=role:in:admin,operator",
                " AND g.name IS DISTINCT FROM $1 AND g.role = ANY($2)",
            ),
            ("q=is_active:eq:true", " AND g.is_active = $1"),
            (
                "q=count:gte:3&q=count:in:1,2",
                " AND g.count >= $1 AND g.count = ANY($2)",
            ),
            (
                "q=created_at:lt:2026-12-01T10:00:00Z",
                " AND g.created_at < $1",
            ),
        ] {
            assert_eq!(build_sql(raw).unwrap(), expected, "{raw}");
        }
    }

    #[test]
    fn rejects_bad_filters() {
        for bad in [
            "q=nope:eq:1",
            "q=is_active:like:t",
            "q=is_active:eq:yes",
            "q=id:eq:x",
            "q=role:eq:root",
            "q=role:in:admin,root",
            "q=name:gt:a",
            "q=count:eq:many",
            "q=count:like:1",
            "q=created_at:gte:yesterday",
            "s=nope",
            "field=x",
        ] {
            assert!(
                matches!(build_sql(bad), Err(ApiError::Validation(_))),
                "expected validation error for '{bad}'"
            );
        }
    }
}
