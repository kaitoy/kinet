# Jev-Compatible Decision API Suggestions Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Integrate a configurable Jev-compatible Decision API client (supporting TypeSafe AI Jev, Microsoft Decision 1.1, and Gemini Decision 1) into `kinet-api` and `TicketDetail` so operators receive automatic, non-blocking suggestions for Priority, type-specific fields, and Linked Tickets with one-click Accept and Dismiss.

**Architecture:** `kinet-api` loads optional `DecisionApiConfig` presets/overrides from environment variables and injects `Option<Arc<DecisionClient>>` into `AppState`. `POST /api/v1/tickets/{id}/suggestions` pre-filters up to 8 active candidate tickets in PostgreSQL (`pg_trgm` + `affected_service` boost, excluding self, archived, and already-linked tickets) and evaluates Priority, type-specific enum fields, and candidate link types in a single batched Decision API request. In `web/src/ops/`, `useTicketSuggestions` fetches automatically on ticket open and debounced (`600ms`) on title/description edits with `AbortController` cancellation, rendering inline `SuggestionChip` and Suggested Links controls that apply immediately via PowerSync optimistic mutations.

**Tech Stack:** Rust (`axum`, `reqwest` with `rustls-tls`, `sqlx`, `utoipa`), PostgreSQL (`pg_trgm`), TypeScript / React 19, `@hey-api/openapi-ts`, PowerSync Web SDK (`updateTicketOptimistic`, `addLinkOptimistic`), Vitest + Testing Library.

**Spec:** `docs/superpowers/specs/2026-12-07-decision-api-suggestions-design.md`

## Global Constraints

- All documentation, code comments, commit messages, and PR/issue text must be written in English.
- Every added or modified public Rust symbol needs `///` doc comments; every exported TypeScript component, hook, function, type, and interface needs JSDoc (`/** ... */`).
- Strict architectural boundary: never import anything from `web/src/ops/`, `@powersync/*`, or `@journeyapps/wa-sqlite` into `web/src/portal/`, `web/src/auth/`, or `web/src/shared/`.
- Decision API credentials (`DECISION_API_KEY`) must never be sent to the browser, serialized into responses, or printed in `Debug`/tracing output.
- OpenAPI 3.1 (`crates/kinet-api/openapi.json`) and generated TypeScript bindings (`web/src/generated/api/`) must be regenerated cleanly via `export_openapi` and `npm run generate:api` (never hand-edited).
- Static & test gates must pass with zero warnings: `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test`, `npm run build`, and `npm test -- --run`.

## Review Focus

1. **Transient upstream errors vs permanent disable**: A network error or HTTP `502`/`504` from `/suggestions` must NOT set the session-level disabled cache; only an explicit `200 OK` with `enabled: false` stops further requests for the session. (Pinned in Task 5.)
2. **Gemini/Microsoft/Jev wire variance & invalid model outputs**: A Decision API answer that omits `choice` (only returning `probabilities`), returns string confidence (`"high"`/`"medium"`/`"low"`), returns an option key outside the allowed enum set, or emits `NaN`/out-of-range values must safely select/clamp valid options or discard invalid ones so suggestions never break PowerSync upload validation. (Pinned in Task 2.)
3. **Unsaved draft preservation on detail-field Accept**: Accepting a type-specific field suggestion (e.g., Incident `severity`) while the operator has unsaved edits in another detail field (e.g., `impact`) must persist the accepted field via `updateTicketOptimistic` without clobbering the unsaved draft of other fields. (Pinned in Task 6.)
4. **Bidirectional & optimistic link deduplication**: Already-linked tickets (both incoming and outgoing in `ticket_links`, plus optimistically added local links not yet synced to PostgreSQL via `existing_linked_ticket_ids`) must never be suggested as new link candidates, both server-side and client-side. (Pinned in Tasks 3 & 5.)
5. **URL encoding & read-only guard**: `ticket.id` must be `encodeURIComponent`-encoded when calling `/api/v1/tickets/{id}/suggestions`, and `readOnly` views (archived tickets) must never trigger suggestion requests or render Accept/Dismiss controls. (Pinned in Task 5 & 6.)

## File Structure

- `crates/kinet-api/Cargo.toml` — add `reqwest` (`json`, `rustls-tls`, no default features).
- `crates/kinet-api/src/config.rs` — add `DecisionApiProvider`, `DecisionContextField`, `DecisionApiConfig` (redacted `Debug`), and env resolution on `Config`.
- `crates/kinet-api/src/error.rs` — add `ApiError::BadGateway(String)` (`502`) and `ApiError::GatewayTimeout(String)` (`504`).
- `crates/kinet-api/src/decision/mod.rs` — Jev-compatible wire types (`DecisionQuestion`, `DecisionAnswer`, `ConfidenceValue`, `ChoiceResolution`, `resolve_choice_answer`, `DecisionClientError`).
- `crates/kinet-api/src/decision/client.rs` — `DecisionClient` HTTP client wrapping `reqwest::Client`.
- `crates/kinet-api/src/tickets/suggestions.rs` — `POST /api/v1/tickets/{id}/suggestions` handler, PostgreSQL candidate pre-filter, relative-time/context formatter, batched question builder, threshold filter, and `utoipa` schemas.
- `crates/kinet-api/src/tickets/mod.rs` — export `suggestions` module and mount `/api/v1/tickets/{id}/suggestions`.
- `crates/kinet-api/src/lib.rs`, `crates/kinet-api/src/main.rs`, `crates/kinet-api/tests/common/mod.rs` — export `decision` module and wire `pub decision: Option<Arc<DecisionClient>>` into `AppState`.
- `crates/kinet-api/src/openapi.rs` & `crates/kinet-api/openapi.json` — register suggestion endpoint and schemas; re-export OpenAPI 3.1 JSON.
- `crates/kinet-api/tests/suggestions_test.rs` — end-to-end integration tests with in-process mock Decision API HTTP server and PostgreSQL.
- `docker-compose.yml` — pass optional `DECISION_API_*` env vars to `kinet-api`.
- `web/src/generated/api/*` — regenerated TypeScript bindings via `npm run generate:api`.
- `web/src/shared/types.ts` — export documented TypeScript suggestion request/response interfaces.
- `web/src/ops/hooks/useTicketSuggestions.ts` — automatic + debounced suggestion fetching, `AbortController` cancellation, session disabled cache, dismiss state, and live filtering.
- `web/src/ops/components/SuggestionChip.tsx` — reusable inline suggestion chip with confidence badge, Accept, and Dismiss buttons.
- `web/src/ops/components/TicketDetailsFields.tsx` — render inline `SuggestionChip` under matching type-specific enum fields.
- `web/src/ops/components/TicketDetail.tsx` — integrate `useTicketSuggestions`, Priority `SuggestionChip`, detail field suggestion accept/dismiss, and Suggested Links list.
- `web/src/styles.css` — styling for suggestion chips and suggested links using existing CSS tokens.
- `web/src/ops/__tests__/ticket-suggestions.test.tsx` — hook and component tests for triggering, debounce, abort, accept, dismiss, filtering, disabled mode, and error resilience.

---

### Task 1: Decision API Configuration & Provider Presets

**Files:**
- Modify: `crates/kinet-api/src/config.rs`
- Modify: `docker-compose.yml`

**Interfaces:**
- Consumes: existing `Config`, `ConfigError`, `optional_non_empty`, `parse_or_default` in `crates/kinet-api/src/config.rs`.
- Produces:
  - `pub enum DecisionApiProvider { Jev, Microsoft, Gemini }`
  - `pub enum DecisionContextField { State, Input }` (with `pub const fn as_str(&self) -> &'static str`)
  - `pub struct DecisionApiConfig { pub provider: DecisionApiProvider, pub endpoint_url: String, pub api_key: Option<String>, pub model: String, pub timeout_ms: u64, pub auth_header: String, pub context_field: DecisionContextField }` (custom `Debug` redacting `api_key` as `"[REDACTED]"`)
  - `Config.decision_api: Option<DecisionApiConfig>` (`None` in `Config::for_test` and when env vars are unset)

- [ ] **Step 1: Write failing unit tests in `crates/kinet-api/src/config.rs`**

Add a `#[cfg(test)] mod tests` block covering:
- `decision_api_disabled_when_env_unset`: `DATABASE_URL` only -> `config.decision_api.is_none()`.
- `decision_api_provider_presets_resolve_defaults`:
  - `DECISION_API_PROVIDER=jev` -> `endpoint_url == "https://api.typesafe.ai/v1/systemone"`, `model == "jev-latest"`, `auth_header == "Authorization"`, `context_field == DecisionContextField::State`, `timeout_ms == 5000`.
  - `DECISION_API_PROVIDER=gemini` -> `endpoint_url == "https://generativelanguage.googleapis.com/v1beta/decisions"`, `model == "gemini-decision-1"`, `auth_header == "x-goog-api-key"`, `context_field == DecisionContextField::Input`.
  - `DECISION_API_PROVIDER=microsoft` without `DECISION_API_BASE_URL` -> returns `Err(ConfigError::MissingEnv("DECISION_API_BASE_URL"))`.
  - `DECISION_API_PROVIDER=microsoft` + `DECISION_API_BASE_URL=https://my.services.ai.azure.com` -> `endpoint_url == "https://my.services.ai.azure.com/providers/microsoft/v1/systemone"`, `model == "Decision-1.1"`, `auth_header == "api-key"`, `context_field == DecisionContextField::State`.
- `decision_api_infers_provider_from_url_and_preserves_full_endpoint`:
  - `DECISION_API_BASE_URL=https://generativelanguage.googleapis.com/v1beta/decisions` -> infers `Gemini`, keeps `endpoint_url` verbatim without duplicating `/v1beta/decisions`.
  - `DECISION_API_BASE_URL=https://foo.services.ai.azure.com/providers/microsoft/v1/systemone/` -> infers `Microsoft`, strips trailing `/`, does not duplicate path.
  - `DECISION_API_BASE_URL=http://127.0.0.1:9999` -> infers `Jev`, resolves to `http://127.0.0.1:9999/v1/systemone`.
- `decision_api_supports_explicit_overrides_and_validates_bounds`:
  - `DECISION_API_PATH`, `DECISION_API_MODEL`, `DECISION_API_AUTH_HEADER`, `DECISION_API_CONTEXT_FIELD`, `DECISION_API_TIMEOUT_MS` all override preset defaults.
  - Invalid `DECISION_API_BASE_URL` (missing `http://`/`https://`), invalid `DECISION_API_PROVIDER`, invalid `DECISION_API_CONTEXT_FIELD`, invalid `DECISION_API_AUTH_HEADER` (invalid HTTP header name), and `DECISION_API_TIMEOUT_MS` outside `100..=60000` return `Err(ConfigError::InvalidValue { .. })`.
- `decision_api_debug_redacts_api_key`: `format!("{:?}", cfg)` does NOT contain the raw secret and contains `"[REDACTED]"`.

- [ ] **Step 2: Run unit tests to verify failure**

Run: `cargo test --manifest-path crates/kinet-api/Cargo.toml --lib config::tests`
Expected: FAIL (compile error because `DecisionApiConfig` and `decision_api` do not exist yet).

- [ ] **Step 3: Implement `DecisionApiProvider`, `DecisionContextField`, `DecisionApiConfig`, and env loading in `crates/kinet-api/src/config.rs`**

Follow exact resolution rules from Spec §4.1:
- Validate `DECISION_API_BASE_URL` starts with `http://` or `https://`.
- Validate `auth_header` parses as `axum::http::HeaderName`.
- Implement manual `fmt::Debug` for `DecisionApiConfig` replacing `Some(_)` `api_key` with `Some("[REDACTED]")`.
- Add `///` doc comments on all new public types, fields, and methods.
- Add `DECISION_API_PROVIDER`, `DECISION_API_BASE_URL`, `DECISION_API_PATH`, `DECISION_API_KEY`, `DECISION_API_MODEL`, `DECISION_API_TIMEOUT_MS`, `DECISION_API_AUTH_HEADER`, and `DECISION_API_CONTEXT_FIELD` passthrough lines (defaulting to empty `${VAR:-}`) to `kinet-api.environment` in `docker-compose.yml`.

- [ ] **Step 4: Run tests and static checks**

Run: `cargo test --manifest-path crates/kinet-api/Cargo.toml --lib config::tests`
Expected: PASS (all config tests green).

- [ ] **Step 5: Commit**

```bash
git add crates/kinet-api/src/config.rs docker-compose.yml
git commit -m "feat(config): add Decision API provider presets and env configuration"
```

---

### Task 2: Jev-Compatible Decision API HTTP Client

**Files:**
- Modify: `crates/kinet-api/Cargo.toml`
- Modify: `crates/kinet-api/src/error.rs`
- Modify: `crates/kinet-api/src/lib.rs` (declare `pub mod decision;`)
- Create: `crates/kinet-api/src/decision/mod.rs`
- Create: `crates/kinet-api/src/decision/client.rs`

**Interfaces:**
- Consumes: `crate::config::{DecisionApiConfig, DecisionContextField}` from Task 1.
- Produces:
  - `ApiError::BadGateway(String)` (`502 Bad Gateway`, error code `"bad_gateway"`) and `ApiError::GatewayTimeout(String)` (`504 Gateway Timeout`, error code `"gateway_timeout"`) in `crate::error`.
  - `pub enum DecisionQuestion { Choice { instructions: String, criteria: BTreeMap<String, String> }, Score { instructions: String, criteria: Vec<String> }, Noul { instructions: String } }`
  - `pub enum ConfidenceValue { Numeric(f64), Label(String) }`
  - `pub struct DecisionAnswer { pub answer_type: Option<String>, pub choice: Option<String>, pub probabilities: Option<BTreeMap<String, f64>>, pub noul: Option<f64>, pub probability: Option<f64>, pub score: Option<f64>, pub legend: Option<String>, pub confidence: Option<ConfidenceValue> }`
  - `pub struct ChoiceResolution { pub value: String, pub confidence: f64 }`
  - `pub fn resolve_choice_answer(answer: &DecisionAnswer, allowed: &[&str]) -> Option<ChoiceResolution>`
  - `pub enum DecisionClientError { Timeout, UpstreamStatus(u16), Transport(String), InvalidResponse(String), InvalidConfig(String) }` (implements `Into<ApiError>`: `Timeout -> ApiError::GatewayTimeout`, others -> `ApiError::BadGateway`)
  - `pub struct DecisionClient` with `pub fn new(config: DecisionApiConfig) -> Result<Self, DecisionClientError>` and `pub async fn evaluate(&self, context: &str, questions: &BTreeMap<String, DecisionQuestion>) -> Result<BTreeMap<String, DecisionAnswer>, DecisionClientError>`

- [ ] **Step 1: Add `reqwest` dependency and error variants, then write failing tests in `crates/kinet-api/src/decision/mod.rs` and `client.rs`**

Add `reqwest = { version = "0.12", default-features = false, features = ["json", "rustls-tls"] }` to `crates/kinet-api/Cargo.toml`.

Write unit tests covering:
- `resolve_choice_uses_choice_and_probability`: explicit `choice: "high"` + `probabilities: {"high": 0.91, "low": 0.09}` -> `Some(ChoiceResolution { value: "high", confidence: 0.91 })`.
- `resolve_choice_infers_top_option_when_choice_field_omitted`: `choice: None` + `probabilities: {"sev2": 0.82, "sev3": 0.18}` (Gemini response shape) -> picks `"sev2"` with `0.82`.
- `resolve_choice_ignores_disallowed_options_and_clamps_invalid_scores`: unknown key `"critical": 0.99` ignored in favor of allowed `"urgent": 0.72`; `NaN`/`Infinity` ignored; `1.5` clamped to `1.0`; string confidence `"high"` -> `0.85`, `"medium"` -> `0.65`, `"low"` -> `0.40`.
- `client_sends_jev_microsoft_and_gemini_wire_formats`: spins up an in-process Axum `TcpListener::bind("127.0.0.1:0")` mock server capturing method, path, headers, and JSON body; verifies:
  - Jev config sends `Authorization: Bearer secret-jev` and JSON key `"state"`.
  - Microsoft config sends `api-key: secret-ms` (no `Bearer `) and JSON key `"state"`.
  - Gemini config sends `x-goog-api-key: secret-gem` (no `Bearer `) and JSON key `"input"`.
  - Omitted `api_key` sends no auth header.
- `client_maps_timeout_and_upstream_errors`:
  - Slow mock handler exceeding `timeout_ms: 150` returns `Err(DecisionClientError::Timeout)` -> `ApiError::GatewayTimeout`.
  - HTTP `500` mock handler returns `Err(DecisionClientError::UpstreamStatus(500))` -> `ApiError::BadGateway`.
  - Malformed JSON returns `Err(DecisionClientError::InvalidResponse(_))` -> `ApiError::BadGateway`.

- [ ] **Step 2: Run tests to verify failure**

Run: `cargo test --manifest-path crates/kinet-api/Cargo.toml --lib decision`
Expected: FAIL (compile error / unimplemented functions).

- [ ] **Step 3: Implement `error.rs` variants and `crates/kinet-api/src/decision/{mod.rs, client.rs}`**

- Add `BadGateway(String)` (`502`, `"bad_gateway"`) and `GatewayTimeout(String)` (`504`, `"gateway_timeout"`) to `ApiError` in `crates/kinet-api/src/error.rs`.
- Implement `DecisionQuestion` with `#[serde(tag = "type", rename_all = "snake_case")]`.
- Implement `DecisionAnswer`, `ConfidenceValue` (`#[serde(untagged)]`), and `resolve_choice_answer` (filtering to `allowed`, ignoring non-finite floats, clamping `[0.0, 1.0]`, deterministic tie-breaking).
- Implement `DecisionClient` building `reqwest::Client::builder().timeout(Duration::from_millis(config.timeout_ms)).build()`, constructing JSON payload with `"state"` or `"input"` depending on `config.context_field`, setting the configured auth header (adding `Bearer ` only when `auth_header.eq_ignore_ascii_case("authorization")` and value doesn't already start with `Bearer `), logging upstream errors without secrets, and parsing `{ "answers": { ... } }`.
- Declare `pub mod decision;` in `crates/kinet-api/src/lib.rs` (with `///` doc comments on all public items).

- [ ] **Step 4: Run tests**

Run: `cargo test --manifest-path crates/kinet-api/Cargo.toml --lib decision`
Expected: PASS (all decision client & parser tests green).

- [ ] **Step 5: Commit**

```bash
git add crates/kinet-api/Cargo.toml crates/kinet-api/Cargo.lock crates/kinet-api/src/error.rs crates/kinet-api/src/lib.rs crates/kinet-api/src/decision/
git commit -m "feat(decision): add Jev-compatible Decision API HTTP client"
```

---

### Task 3: Ticket Suggestions Endpoint, Candidate Pre-Filtering, & Integration Tests

**Files:**
- Create: `crates/kinet-api/src/tickets/suggestions.rs`
- Modify: `crates/kinet-api/src/tickets/mod.rs`
- Modify: `crates/kinet-api/src/lib.rs` (`AppState.decision`)
- Modify: `crates/kinet-api/src/main.rs` (construct `DecisionClient` when configured)
- Modify: `crates/kinet-api/tests/common/mod.rs` (construct `DecisionClient` in `test_app_with_config`)
- Create: `crates/kinet-api/tests/suggestions_test.rs`

**Interfaces:**
- Consumes: `crate::decision::{DecisionClient, DecisionQuestion, resolve_choice_answer}`, `crate::auth::OperatorUser`, `crate::domain::{TicketType, Priority, LinkType}`.
- Produces:
  - `AppState.decision: Option<Arc<DecisionClient>>`
  - `POST /api/v1/tickets/{id}/suggestions` handler `pub async fn suggest_ticket_fields(...)`
  - Public `ToSchema` structs: `TicketSuggestionsRequest`, `FieldSuggestion`, `DetailFieldSuggestion`, `LinkedTicketSuggestion`, `TicketSuggestionsResponse`
  - Helper functions: `format_relative_time(timestamp: DateTime<Utc>, now: DateTime<Utc>) -> String`, `suggestable_detail_fields(ticket_type: TicketType) -> &'static [SuggestableDetailField]`

- [ ] **Step 1: Wire `AppState.decision` and write failing unit + integration tests**

In `crates/kinet-api/src/tickets/suggestions.rs` add unit tests:
- `formats_relative_timestamps_cleanly`: `< 60s` -> `"just now"`, `15m` -> `"15m ago"`, `3h` -> `"3h ago"`, `4d` -> `"4d ago"`, `65d` -> `"2mo ago"`, future clock skew -> `"just now"`.
- `builds_expected_questions_per_ticket_type`:
  - `Incident` -> `priority` + `detail__severity` + candidate `link__{i}` questions.
  - `ChangeRequest` -> `priority` + `detail__change_type` + `detail__risk_level`.
  - `Inquiry` -> `priority` + `detail__channel`.
  - `Problem`, `Release`, `Request` -> `priority` only (plus any `link__{i}` candidates).
- `filters_thresholds_matching_values_and_caps_links`:
  - Drops `priority` below `0.50` or matching `req.priority`.
  - Drops `detail_fields` below `0.50` or matching `req.details[field]`.
  - Drops links where choice is `"none"` or confidence `< 0.55`; sorts remaining by `confidence DESC`, then `ticket_key ASC`; caps at `5`.

In `crates/kinet-api/tests/suggestions_test.rs` write `#[sqlx::test(migrations = "./migrations")]` integration tests using `common::test_app_with_config` and an in-process Axum mock Decision API server:
- `enforces_operator_auth_and_returns_disabled_when_unconfigured`:
  - Unauthenticated -> `401`.
  - Requester bearer -> `403`.
  - Operator & Admin bearer with `decision_api: None` -> `200` with `{"enabled": false, "priority": null, "detail_fields": [], "linked_tickets": []}`.
- `returns_priority_detail_and_link_suggestions_for_jev_microsoft_and_gemini`:
  - Seeds active candidate tickets (including one with matching `affected_service`, one archived ticket, one already linked incoming, one already linked outgoing, and one passed in `existing_linked_ticket_ids`).
  - Verifies mock server context excludes self, archived, incoming/outgoing DB links, and `existing_linked_ticket_ids`, and includes the matching `affected_service` candidate first.
  - Verifies `200` response returns expected `priority`, `detail_fields`, and `linked_tickets` across Jev (`Bearer` + `state`), Microsoft (`api-key` + `state`), and Gemini (`x-goog-api-key` + `input`) configs.
- `handles_empty_context_invalid_details_and_upstream_failures`:
  - Non-object `details` (e.g., `details: ["bad"]`) -> `400`.
  - Blank `title` & `description` -> `200` `{ enabled: true, priority: null, detail_fields: [], linked_tickets: [] }` with 0 mock server calls.
  - Mock upstream `500` -> `502` `ErrorResponse` (body does not contain API key).
  - Mock upstream timeout -> `504` `ErrorResponse`.

- [ ] **Step 2: Run unit test to verify failure**

Run: `cargo test --manifest-path crates/kinet-api/Cargo.toml --lib tickets::suggestions`
Expected: FAIL (unimplemented module).

- [ ] **Step 3: Implement `crates/kinet-api/src/tickets/suggestions.rs` and wire router + `AppState`**

- Add `pub decision: Option<Arc<DecisionClient>>` to `AppState` in `crates/kinet-api/src/lib.rs`, initialize it in `main.rs` and `tests/common/mod.rs` from `config.decision_api` (`DecisionClient::new(cfg)`).
- Mount `.route("/api/v1/tickets/{id}/suggestions", post(suggestions::suggest_ticket_fields))` in `crates/kinet-api/src/tickets/mod.rs` and export `pub mod suggestions;`.
- Implement `suggest_ticket_fields` with `#[utoipa::path(...)]` (operation_id `"tickets_suggest"`, tag `"tickets"`, security `("bearer_auth" = [])`):
  - Check `state.decision` first -> early `200 OK` `{ enabled: false, ... }`.
  - Validate `req.details` is object or null; normalize empty title+description early exit.
  - Query PostgreSQL for up to `8` active candidate tickets excluding `id`, bidirectional `ticket_links`, and `existing_linked_ticket_ids` (capped to 200), ordered by `(affected_service_boost + GREATEST(similarity(title, $query), similarity(description, $query))) DESC, updated_at DESC LIMIT 8`.
  - Format deterministic context with relative timestamps and truncated snippets.
  - Build batched `questions` (`priority`, `suggestable_detail_fields(req.ticket_type)`, `link__{i}` for each candidate), call `decision.evaluate(&context, &questions).await`, parse with `resolve_choice_answer`, filter thresholds (`0.50` fields / `0.55` links) and already-matching current values, sort and cap links to `5`.
- Add `///` doc comments on all public structs, fields, and functions.

- [ ] **Step 4: Run backend unit and integration tests**

Run: `cargo test --manifest-path crates/kinet-api/Cargo.toml --lib`
Run (with PostgreSQL running / `DATABASE_URL` set): `cargo test --manifest-path crates/kinet-api/Cargo.toml --test suggestions_test`
Expected: PASS (all unit and integration tests green).

- [ ] **Step 5: Commit**

```bash
git add crates/kinet-api/src/lib.rs crates/kinet-api/src/main.rs crates/kinet-api/src/tickets/ crates/kinet-api/tests/common/mod.rs crates/kinet-api/tests/suggestions_test.rs
git commit -m "feat(tickets): add POST /api/v1/tickets/{id}/suggestions endpoint"
```

---

### Task 4: OpenAPI 3.1 Spec Export & Generated TypeScript API Bindings

**Files:**
- Modify: `crates/kinet-api/src/openapi.rs`
- Modify: `crates/kinet-api/openapi.json` (generated via `export_openapi`)
- Modify: `web/src/generated/api/*` (generated via `npm run generate:api`)
- Modify: `web/src/shared/types.ts`

**Interfaces:**
- Consumes: `crate::tickets::suggestions::{suggest_ticket_fields, TicketSuggestionsRequest, TicketSuggestionsResponse, FieldSuggestion, DetailFieldSuggestion, LinkedTicketSuggestion}` from Task 3.
- Produces:
  - Updated `crates/kinet-api/openapi.json` with `/api/v1/tickets/{id}/suggestions`.
  - Regenerated `web/src/generated/api/types.gen.ts` & `sdk.gen.ts`.
  - Exported documented TS interfaces in `web/src/shared/types.ts`: `FieldSuggestion`, `DetailFieldSuggestion`, `LinkedTicketSuggestion`, `TicketSuggestionsRequest`, `TicketSuggestionsResponse`.

- [ ] **Step 1: Update `openapi.rs` test expectation first**

Add `"/api/v1/tickets/{id}/suggestions"` to `expected_paths` in `crates/kinet-api/src/openapi.rs::tests::generates_valid_openapi_3_1_with_all_expected_paths_and_security`.

- [ ] **Step 2: Run OpenAPI unit test to verify failure**

Run: `cargo test --manifest-path crates/kinet-api/Cargo.toml --lib openapi::tests`
Expected: FAIL with `"OpenAPI spec is missing expected path '/api/v1/tickets/{id}/suggestions'"`.

- [ ] **Step 3: Register path & schemas in `openapi.rs`, regenerate OpenAPI JSON + TS bindings, and export TS types**

- Add `crate::tickets::suggestions::suggest_ticket_fields` to `paths(...)` and `TicketSuggestionsRequest`, `FieldSuggestion`, `DetailFieldSuggestion`, `LinkedTicketSuggestion`, `TicketSuggestionsResponse` to `components(schemas(...))` in `crates/kinet-api/src/openapi.rs`.
- Run `cargo run --manifest-path crates/kinet-api/Cargo.toml --bin export_openapi -- --output crates/kinet-api/openapi.json`.
- Run `npm --prefix web run generate:api`.
- Add JSDoc-documented `FieldSuggestion`, `DetailFieldSuggestion`, `LinkedTicketSuggestion`, `TicketSuggestionsRequest`, and `TicketSuggestionsResponse` interfaces to `web/src/shared/types.ts` matching the generated contract (no imports from `ops/`).

- [ ] **Step 4: Verify OpenAPI test and TypeScript type-check**

Run: `cargo test --manifest-path crates/kinet-api/Cargo.toml --lib openapi::tests`
Run: `npm --prefix web exec tsc -- --noEmit`
Expected: PASS (both green).

- [ ] **Step 5: Commit**

```bash
git add crates/kinet-api/src/openapi.rs crates/kinet-api/openapi.json web/src/generated/api/ web/src/shared/types.ts
git commit -m "feat(openapi): export ticket suggestions endpoint and regenerate TS API bindings"
```

---

### Task 5: Frontend `useTicketSuggestions` Hook

**Files:**
- Create: `web/src/ops/hooks/useTicketSuggestions.ts`
- Create: `web/src/ops/__tests__/ticket-suggestions.test.tsx` (hook test section; expanded with UI tests in Task 6)

**Interfaces:**
- Consumes: `apiFetch` (`web/src/shared/api.ts`), `TicketRecord`, `TicketLinkRecord`, `FieldSuggestion`, `LinkedTicketSuggestion`, `TicketSuggestionsRequest`, `TicketSuggestionsResponse` (`web/src/shared/types.ts`).
- Produces:
  - `export interface UseTicketSuggestionsParams { ticket: TicketRecord | null; titleDraft: string; descriptionDraft: string; detailsDraft: Record<string, string>; links: TicketLinkRecord[]; readOnly?: boolean; debounceMs?: number; }`
  - `export interface UseTicketSuggestionsResult { prioritySuggestion: FieldSuggestion | null; detailSuggestions: Record<string, FieldSuggestion>; linkedTicketSuggestions: LinkedTicketSuggestion[]; isLoading: boolean; dismissPriority: (value: string) => void; dismissDetailField: (field: string, value: string) => void; dismissLinkedTicket: (ticketId: string, linkType: LinkType) => void; }`
  - `export function useTicketSuggestions(params: UseTicketSuggestionsParams): UseTicketSuggestionsResult`
  - `export function resetDecisionSuggestionsCacheForTests(): void`

- [ ] **Step 1: Write failing hook unit tests in `web/src/ops/__tests__/ticket-suggestions.test.tsx`**

Test cases using Vitest (`vi.useFakeTimers()` where appropriate + mocked `globalThis.fetch`):
- `fetches immediately on ticket open and encodes ticket id with encodeURIComponent`.
- `debounces title and description edits by 600ms and aborts stale in-flight requests via AbortController`.
- `aborts in-flight request when switching to another ticket`.
- `skips fetching when readOnly is true or both title and description are blank`.
- `caches enabled: false for the session and stops further requests, but does NOT disable on HTTP 502/network errors`.
- `hides suggestions that match current ticket priority, details, or existing bidirectional links, and suppresses dismissed values per ticket`.

- [ ] **Step 2: Run frontend tests to verify failure**

Run: `npm --prefix web test -- --run src/ops/__tests__/ticket-suggestions.test.tsx`
Expected: FAIL (module `useTicketSuggestions.ts` not found).

- [ ] **Step 3: Implement `web/src/ops/hooks/useTicketSuggestions.ts`**

- Keep module-level `let decisionSuggestionsDisabled = false;` and `resetDecisionSuggestionsCacheForTests()` (also reset cache if `subscribeAuthSession` notifies logout/session change so re-login re-checks!).
- Track `lastFetchedTicketIdRef` to distinguish initial ticket open (`0ms` delay) vs same-ticket draft edit (`debounceMs`, default `600ms`).
- Compute `existingLinkedIds` from `links` (extracting peer ID for both outgoing and incoming links) and build a stable request signature `(ticket.id, ticket.ticket_type, titleDraft.trim(), descriptionDraft.trim(), affectedService)` to skip duplicate identical fetches.
- Use `AbortController` per request; ignore `AbortError`; swallow transient HTTP/network failures silently without setting `decisionSuggestionsDisabled`.
- Only set `decisionSuggestionsDisabled = true` on `response.enabled === false`.
- Compute filtered `prioritySuggestion`, `detailSuggestions` map (`Record<string, FieldSuggestion>`), and `linkedTicketSuggestions` via `useMemo` against current `ticket.priority`, `ticket.details`, `links`, and per-ticket `dismissedKeys`.
- Add JSDoc comments on all exported types and functions.

- [ ] **Step 4: Run hook tests**

Run: `npm --prefix web test -- --run src/ops/__tests__/ticket-suggestions.test.tsx`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add web/src/ops/hooks/useTicketSuggestions.ts web/src/ops/__tests__/ticket-suggestions.test.tsx
git commit -m "feat(ops): add useTicketSuggestions hook with debounce, cancellation, and filtering"
```

---

### Task 6: Inline Accept/Dismiss UI (`SuggestionChip`, `TicketDetailsFields`, `TicketDetail`, `styles.css`) & Full Verification

**Files:**
- Create: `web/src/ops/components/SuggestionChip.tsx`
- Modify: `web/src/ops/components/TicketDetailsFields.tsx`
- Modify: `web/src/ops/components/TicketDetail.tsx`
- Modify: `web/src/styles.css`
- Modify: `web/src/ops/__tests__/ticket-suggestions.test.tsx`

**Interfaces:**
- Consumes: `useTicketSuggestions` from Task 5; `updateTicketOptimistic`, `addLinkOptimistic` (`web/src/ops/sync/mutations.ts`); `formatSnakeLabel` (`web/src/ops/ticketFieldMeta.ts`).
- Produces:
  - `export interface SuggestionChipProps { fieldLabel: string; valueLabel: string; confidence: number; disabled?: boolean; onAccept: () => void; onDismiss: () => void; }`
  - `export function SuggestionChip(props: SuggestionChipProps)`
  - Optional props on `TicketDetailsFieldsProps`: `suggestions?: Record<string, FieldSuggestion>`, `onAcceptSuggestion?: (field: string, value: string) => void`, `onDismissSuggestion?: (field: string, value: string) => void`.

- [ ] **Step 1: Add failing `TicketDetail` component tests to `web/src/ops/__tests__/ticket-suggestions.test.tsx`**

Test cases:
- `renders inline priority, incident severity, and linked ticket suggestions and applies them via optimistic mutations on Accept`:
  - Renders `TicketDetail` with an incident ticket (`priority: 'medium'`, `details: { impact: 'Checkout errors' }`), mocked `/api/v1/tickets/{id}/suggestions` returning `priority: { value: 'urgent', confidence: 0.92 }`, `detail_fields: [{ field: 'severity', value: 'sev1', confidence: 0.88 }]`, and `linked_tickets: [{ ticket_id: peerId, ticket_key: 'CHG-12', title: 'Deploy proxy', ticket_type: 'change_request', status: 'completed', link_type: 'caused_by', confidence: 0.81 }]`.
  - Verifies confidence percentages (`92%`, `88%`, `81%`) and labels appear inline.
  - Edits `impact` input to an unsaved value (`'Checkout 503s'`), then clicks **Accept** on `severity` -> asserts `updateTicketOptimistic` is called with merged details including `severity: 'sev1'` AND the unsaved `impact` input value remains `'Checkout 503s'`.
  - Clicks **Accept** on Priority -> asserts `updateTicketOptimistic(db, ticket.id, { priority: 'urgent' })`.
  - Clicks **Accept** on Linked Ticket -> asserts `addLinkOptimistic(db, { source_ticket_id: ticket.id, target_ticket_id: peerId, link_type: 'caused_by', created_by: currentUserId })`.
- `dismisses priority, detail, and linked ticket suggestions without mutating ticket`:
  - Clicks **Dismiss** on each -> disappears from DOM and calls zero optimistic mutations.
- `renders no suggestion UI when disabled or readOnly, and keeps editing functional on upstream 502`.

- [ ] **Step 2: Run component tests to verify failure**

Run: `npm --prefix web test -- --run src/ops/__tests__/ticket-suggestions.test.tsx`
Expected: FAIL (UI does not render suggestions yet).

- [ ] **Step 3: Implement `SuggestionChip`, update `TicketDetailsFields`, `TicketDetail`, and `styles.css`**

- Create `web/src/ops/components/SuggestionChip.tsx` with JSDoc: displays `"Suggested:"`, `valueLabel`, confidence badge (`${Math.round(confidence * 100)}%`), **Accept** button (`aria-label={`Accept suggested ${fieldLabel} ${valueLabel}`}`), and **Dismiss** button (`aria-label={`Dismiss suggested ${fieldLabel} ${valueLabel}`}`).
- Update `web/src/ops/components/TicketDetailsFields.tsx`: render `<SuggestionChip>` directly beneath each enum `<select>` when `!disabled` and `suggestions?.[field.key]` is present.
- Update `web/src/ops/components/TicketDetail.tsx`:
  - Call `useTicketSuggestions({ ticket, titleDraft, descriptionDraft, detailsDraft, links, readOnly })`.
  - Render `<SuggestionChip>` beneath the Priority `<select>` when `!readOnly && prioritySuggestion`.
  - Pass `detailSuggestions` + `onAcceptSuggestion` + `onDismissSuggestion` to `<TicketDetailsFields>`. On accept of `(field, value)`: update `detailsDraft` via `setDetailsDraft((prev) => ({ ...prev, [field]: value }))` and persist `{ ...(currentTicket.details as Record<string, unknown>), [field]: value }` via `updateTicketOptimistic`. Ensure the `detailsDraft` synchronization effect only resets all fields when `ticket.id` or `ticket.ticket_type` changes, and when `serializedTicketDetails` updates for the same ticket, merges incoming persisted values only for fields that were not locally modified (or updates the accepted field without overwriting dirty sibling inputs).
  - In Linked Tickets section, render a `<div className="ops-suggested-links">` block above the "Add Link" form when `!readOnly && linkedTicketSuggestions.length > 0`, listing each candidate with `link_type` badge, `ticket_key`, `title`, status pill, confidence `%`, **Accept** (`addLinkOptimistic`), and **Dismiss**.
- Add compact, high-contrast styles (`.ops-suggestion-chip`, `.ops-suggestion-meta`, `.ops-suggestion-confidence`, `.ops-suggestion-actions`, `.ops-suggested-links`, `.ops-suggested-link-row`) in `@layer components` of `web/src/styles.css` using existing CSS variables.

- [ ] **Step 4: Run full backend + frontend build, lint, format, and test verification**

Run:
- `cargo fmt --manifest-path crates/kinet-api/Cargo.toml --check`
- `cargo clippy --manifest-path crates/kinet-api/Cargo.toml --all-targets -- -D warnings`
- `cargo test --manifest-path crates/kinet-api/Cargo.toml`
- `npm --prefix web run build`
- `npm --prefix web test -- --run`

Expected: ALL commands exit `0` with zero warnings and zero test failures (including `operator-ui.test.tsx` and `bundle-isolation.test.ts`).

- [ ] **Step 5: Commit**

```bash
git add web/src/ops/components/SuggestionChip.tsx web/src/ops/components/TicketDetailsFields.tsx web/src/ops/components/TicketDetail.tsx web/src/styles.css web/src/ops/__tests__/ticket-suggestions.test.tsx
git commit -m "feat(ops): add inline Decision API suggestions with one-click accept in TicketDetail"
```
