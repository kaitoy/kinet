# Jev-Compatible Decision API Suggestions Design (#19)

## 1. Intent & Problem Statement

When operators open or edit a ticket in the `kinet` Operator Workbench (`TicketDetail`), triaging Priority, type-specific classification fields (such as Incident `severity` or Change Request `change_type`/`risk_level`), and related Linked Tickets requires scanning context and manually checking active tickets.

Integrating a **Jev-compatible Decision API**—supporting **TypeSafe AI Jev**, **Microsoft Decision 1.1** (Azure / Microsoft Foundry), and **Gemini Decision 1** (Google AI), plus compatible gateways—lets `kinet` evaluate the ticket's title, description, details, and candidate active tickets in a single structured classification pass. Suggestions appear inline with calibrated confidence indicators so operators can accept or dismiss them in one click while preserving `kinet`'s 0ms local-first editing experience.

## 2. Goals, Non-Goals, and Anti-Goals

### Goals
- Proxy all Decision API calls server-side through `kinet-api` so API credentials never reach the browser.
- Support TypeSafe AI Jev, Microsoft Decision 1.1, and Gemini Decision 1 through one unified Jev-compatible HTTP client using provider presets with explicit environment-variable overrides.
- Evaluate Priority, applicable type-specific enum fields, and pre-filtered candidate Linked Tickets in a **single batched Decision API request**.
- Degrade cleanly when unconfigured (`enabled: false` response, zero errors, zero UI clutter) and fail non-blockingly if the upstream service times out or errors.
- Trigger suggestions automatically when opening a ticket detail view and (debounced) after editing title or description, cancelling stale requests with `AbortController`.
- Apply accepted suggestions immediately via PowerSync optimistic mutations (`updateTicketOptimistic`, `addLinkOptimistic`), hiding suggestions that already match current values or existing links.
- Keep OpenAPI 3.1 (`crates/kinet-api/openapi.json`) and generated TypeScript API bindings (`web/src/generated/api/`) strictly in sync, and preserve strict bundle isolation (`/portal/*` remains zero-WASM, zero-Decision-UI).

### Non-Goals
- Runtime-customizable ticket fields and selectable option lists (tracked in #20; however, suggestion field metadata will live in a single cohesive module so #20 can later feed dynamic metadata into it).
- Auto-applying suggestions without explicit operator confirmation.
- Exposing suggestions in the Requester Portal (`/portal/*`).
- Multimodal inputs (images, PDFs, audio) in this iteration; context is formatted plain text.
- Database schema migrations (none are required; candidate pre-filtering uses existing `tickets`, `ticket_links`, and `pg_trgm` indexes).

### Anti-Goals
- Never block or delay 0ms local-first typing, saving, or tab switching waiting on Decision API latency.
- Never expose Decision API keys, auth headers, or raw upstream error payloads to clients or logs.
- Never spam upstream requests on every keystroke or keep polling once the backend reports the feature disabled.

## 3. Approaches Considered

| Approach | Summary | Trade-offs |
|---|---|---|
| **A. Unified Preset Adapter + Single-Pass Batched Evaluation (Selected)** | One Jev-compatible HTTP client with provider presets (`jev`, `microsoft`, `gemini`) + env overrides. Evaluates Priority, type-specific enum fields, and up to 8 pre-filtered candidate links (`choice` over `none` + 5 `LinkType` values) in **1 upstream HTTP round-trip**. | Lowest latency and lowest token cost (shared input context evaluated once). Requires thoughtful thresholds for `none` vs link types in a single softmax. |
| **B. Unified Preset Adapter + Two-Stage Link Scoring** | Stage 1 evaluates field `choice` questions + per-candidate `noul` relevance for ~15 candidates; Stage 2 calls upstream again to classify `LinkType` for relevant candidates. | Potentially sharper link-type separation when many candidates exist, but doubles latency and input-token cost whenever candidates match. |
| **C. Separate Per-Vendor Trait Implementations** | Independent `JevClient`, `MicrosoftDecisionClient`, and `GeminiDecisionClient` behind a trait. | Cleaner if vendors diverge heavily (e.g., multimodal wire formats), but adds boilerplate and reduces flexibility for custom Jev-compatible gateways. |

**Selection**: Approach **A** was chosen because Jev, Microsoft Decision 1.1, and Gemini Decision 1 share the same `questions` (`choice`/`score`/`noul`) and `answers` core protocol and are specifically optimized for evaluating many parallel questions over one shared context with zero output tokens.

## 4. Architecture & Backend Design (`crates/kinet-api`)

### 4.1 Configuration & Provider Presets (`crates/kinet-api/src/config.rs`)

Add `pub decision_api: Option<DecisionApiConfig>` to `Config` (default `None` in `Config::for_test`).

#### Provider Presets

| Provider (`DECISION_API_PROVIDER`) | Default Base URL | Default Endpoint Path | Default Model | Default Auth Header | Default Context Field |
|---|---|---|---|---|---|
| `jev` | `https://api.typesafe.ai` | `/v1/systemone` | `jev-latest` | `Authorization` (`Bearer <key>`) | `state` |
| `microsoft` | *(required via `DECISION_API_BASE_URL`)* | `/providers/microsoft/v1/systemone` | `Decision-1.1` | `api-key` (raw `<key>`) | `state` |
| `gemini` | `https://generativelanguage.googleapis.com` | `/v1beta/decisions` | `gemini-decision-1` | `x-goog-api-key` (raw `<key>`) | `input` |

#### Environment Variables & Resolution Rules

- `DECISION_API_PROVIDER` (optional): `jev` | `microsoft` | `gemini` (case-insensitive).
- `DECISION_API_BASE_URL` (optional): Base URL or full endpoint URL.
- `DECISION_API_PATH` (optional): Custom path suffix overriding the preset default path.
- `DECISION_API_KEY` (optional): API key / bearer token. Stored in a wrapper or custom `Debug` impl that redacts the value (`[REDACTED]`). If omitted, no auth header is sent (allowing unauthenticated local gateways or mock servers).
- `DECISION_API_MODEL` (optional): Model identifier overriding the preset default.
- `DECISION_API_TIMEOUT_MS` (optional): Request timeout in milliseconds (`u64`, default `5000`, valid range `100..=60000`).
- `DECISION_API_AUTH_HEADER` (optional): Header name overriding preset default (e.g., `Authorization`, `api-key`, `x-goog-api-key`). When header name is `Authorization` (case-insensitive), sends `Bearer <key>` (unless `<key>` already starts with `Bearer `); for any other header name, sends `<key>` verbatim.
- `DECISION_API_CONTEXT_FIELD` (optional): `state` | `input`, overriding preset default.

**Activation & Inference**:
1. If both `DECISION_API_BASE_URL` and `DECISION_API_PROVIDER` are unset/empty, `decision_api` is `None` (feature disabled; no startup error).
2. If `DECISION_API_PROVIDER` is omitted while `DECISION_API_BASE_URL` is set, infer preset:
   - `gemini` if base URL contains `generativelanguage.googleapis.com` or `DECISION_API_MODEL` starts with `gemini-`.
   - `microsoft` if base URL contains `/providers/microsoft/` or `services.ai.azure.com` or `cognitiveservices.azure.com`.
   - `jev` otherwise.
3. Full endpoint URL resolution:
   - Validate base URL begins with `http://` or `https://`.
   - Trim trailing `/` from `DECISION_API_BASE_URL`.
   - If `DECISION_API_PATH` is explicitly set, append it (ensuring single `/`).
   - Otherwise, if `DECISION_API_BASE_URL` already ends with `/systemone` or `/decisions`, use it verbatim; else append the preset's default path.
4. `docker-compose.yml` passes `DECISION_API_PROVIDER`, `DECISION_API_BASE_URL`, `DECISION_API_PATH`, `DECISION_API_KEY`, `DECISION_API_MODEL`, `DECISION_API_TIMEOUT_MS`, `DECISION_API_AUTH_HEADER`, and `DECISION_API_CONTEXT_FIELD` (all defaulting to empty) into `kinet-api`.

### 4.2 Decision API Client (`crates/kinet-api/src/decision/`)

Add `reqwest = { version = "0.12", default-features = false, features = ["json", "rustls-tls"] }` to `crates/kinet-api/Cargo.toml`.

Create module `crates/kinet-api/src/decision/`:
- `mod.rs`: Public exports and shared domain-agnostic wire types (`DecisionQuestion`, `DecisionAnswer`, `DecisionResponse`, `DecisionClientError`).
- `client.rs`: `DecisionClient` holding `reqwest::Client` + `DecisionApiConfig`, injected via `Option<Arc<DecisionClient>>` on `AppState`.

#### Wire Request Format
Supports all three Jev question primitives (`choice`, `score`, `noul`) serialized cleanly:
```json
{
  "model": "jev-latest",
  "state": "<formatted context>",
  "questions": {
    "priority": {
      "type": "choice",
      "instructions": "Select the most appropriate ITSM ticket priority.",
      "criteria": {
        "urgent": "Critical production outage or severe security/business impact requiring immediate action.",
        "high": "Major degradation or time-sensitive issue affecting multiple users or key workflows.",
        "medium": "Standard operational issue or request with moderate impact or workaround.",
        "low": "Minor inconvenience, cosmetic issue, or non-urgent informational inquiry."
      }
    }
  }
}
```
When `context_field == ContextField::Input` (Gemini preset), the context property is serialized as `"input"` instead of `"state"`.

#### Tolerant Wire Response Parsing
Provider responses all return an `answers` object keyed by question ID, with minor field variations across Jev, Microsoft Decision 1.1, and Gemini Decision 1. Each answer entry deserializes tolerantly:
- `choice`: `Option<String>` (explicit selected option key)
- `probabilities`: `Option<BTreeMap<String, f64>>` (per-option probability distribution)
- `noul`: `Option<f64>` (Jev binary probability)
- `probability`: `Option<f64>` (Microsoft / Gemini binary probability)
- `score`: `Option<f64>` (rubric score)
- `legend`: `Option<String>` (rubric legend)
- `confidence`: `Option<ConfidenceValue>` where `ConfidenceValue` accepts either a JSON number (`f64`) or a string (`"high"` -> `0.85`, `"medium"` -> `0.65`, `"low"` -> `0.40`).

For `choice` questions, `resolve_choice_answer(&answer, allowed_options)`:
1. Filters `probabilities` to keys in `allowed_options` (ignoring any unknown keys).
2. Picks the winning option:
   - If `answer.choice` is present and in `allowed_options`, use it; its confidence is `probabilities[choice]` if present, else numeric/mapped `confidence`, else `0.0`.
   - Otherwise, if `probabilities` has valid allowed entries, pick the key with the highest finite probability (tie-breaking deterministically by key order) and use that probability as `confidence`.
3. Clamps `confidence` to `[0.0, 1.0]` and rejects `NaN`/infinite values.

#### Upstream Error Mapping
Add `ApiError::BadGateway(String)` (`502`) and `ApiError::GatewayTimeout(String)` (`504`) in `crates/kinet-api/src/error.rs` (returning standard `ErrorResponse` JSON).
- Request timeout -> `ApiError::GatewayTimeout("Decision API request timed out")`.
- Network failure, non-2xx upstream status, or invalid JSON -> log structured warning/error server-side (status code + brief diagnostic, never API key or full body) and return `ApiError::BadGateway("Decision API request failed")`.

### 4.3 Suggestion Endpoint (`POST /api/v1/tickets/{id}/suggestions`)

Located in `crates/kinet-api/src/tickets/suggestions.rs`, mounted in `tickets::router()`, and annotated with `#[utoipa::path]` + registered in `crates/kinet-api/src/openapi.rs`.

- **Authentication**: `OperatorUser` (`operator` and `admin` allowed; `requester` gets `403 Forbidden`; unauthenticated gets `401 Unauthorized`).
- **Request Body (`TicketSuggestionsRequest`)**:
  ```rust
  pub struct TicketSuggestionsRequest {
      pub ticket_type: TicketType,
      pub title: String,
      #[serde(default)]
      pub description: String,
      #[serde(default)]
      pub priority: Option<Priority>,
      #[serde(default)]
      pub details: serde_json::Value, // must be JSON object or null (defaults to {})
      #[serde(default)]
      pub existing_linked_ticket_ids: Vec<Uuid>,
  }
  ```
  *Why accept current draft fields in the request body instead of only reading PostgreSQL?*
  1. Operators receive updated suggestions while editing title/description **before** clicking Save.
  2. Newly created optimistic tickets (which exist in OPFS SQLite immediately at 0ms before PowerSync finishes uploading to PostgreSQL) can still receive suggestions without failing with `404 Not Found`.

- **Early exits (0 upstream calls)**:
  1. If `state.decision_client.is_none()` -> return `200 OK` with `{ enabled: false, priority: None, detail_fields: [], linked_tickets: [] }`.
  2. Validate `details` is an object or null (`400 Bad Request` otherwise); cap `existing_linked_ticket_ids` to 200 entries (deduplicated) and truncate overly long title/description strings cleanly before formatting context (e.g., title max 500 chars, description max 4000 chars) to bound upstream payload size.
  3. If both `title.trim()` and `description.trim()` are empty -> return `200 OK` with `{ enabled: true, priority: None, detail_fields: [], linked_tickets: [] }`.

#### PostgreSQL Candidate Pre-Filtering for Linked Tickets
Query up to **8** active candidate tickets (`LIMIT 8`) from PostgreSQL:
- Exclude `is_archived = TRUE`.
- Exclude `id = $ticket_id`.
- Exclude any ticket already linked to `$ticket_id` in `ticket_links` (in either direction: `source_ticket_id = $1 OR target_ticket_id = $1`).
- Exclude any UUID present in `req.existing_linked_ticket_ids`.
- Ranking expression:
  - Extract optional `affected_service` from `req.details.get("affected_service")` (non-empty trimmed string, lowercased).
  - Query text = `"{title} {description}"` truncated to 500 chars for `pg_trgm` `similarity()`.
  - `ORDER BY (same_affected_service_boost + GREATEST(similarity(title, $query), similarity(description, $query))) DESC, updated_at DESC LIMIT 8`
    where `same_affected_service_boost` is `1.0` when `lower(trim(details->>'affected_service')) = $affected_service` (and `$affected_service` is non-null), else `0.0`.

#### Context Formatting & Question Construction
Format a clean, deterministic plain-text context block using `Utc::now()` for human-readable relative timestamps (`just now`, `12m ago`, `3h ago`, `4d ago`, `2mo ago`):
```text
Current Ticket:
- Type: incident
- Title: Checkout API returning 503 timeouts
- Description: Customers report failed payments since 14:00 UTC...
- Details: affected_service=payments

Candidate Active Tickets (for potential linking):
[C0] INC-000041 (incident, status: in_progress, priority: urgent, updated 15m ago, service: payments): Payment gateway connection pool exhausted — Connections to Stripe proxy timing out...
[C1] CHG-000018 (change_request, status: completed, priority: high, updated 2h ago): Upgrade payment proxy TLS library — Deployed v2.4 to prod payment nodes...
```

Build one batched `questions` map:
1. `priority`: `choice` over `["urgent", "high", "medium", "low"]`.
2. Applicable type-specific bounded enum fields (returned by a dedicated helper `suggestable_detail_fields(ticket_type)`):
   - `TicketType::Incident` -> `detail__severity`: `choice` over `["sev1", "sev2", "sev3", "sev4"]`
   - `TicketType::ChangeRequest` -> `detail__change_type`: `choice` over `["standard", "normal", "emergency"]`; `detail__risk_level`: `choice` over `["low", "medium", "high"]`
   - `TicketType::Inquiry` -> `detail__channel`: `choice` over `["portal", "email", "chat", "phone"]`
   - (`Problem`, `Release`, `Request` currently have only free-text/timestamp fields, so no detail choice questions are added for them.)
3. For each pre-filtered candidate `i` (`0..candidates.len()`):
   - `link__{i}`: `choice` over `["none", "caused_by", "resolved_by", "included_in", "duplicates", "related_to"]`, instructing the model to classify the directed relationship from the Current Ticket to `[C{i}]` (`ticket_key`), choosing `none` if there is no meaningful link.

#### Thresholds, Filtering & Response Schema
- **Field confidence threshold**: `0.50` (`MIN_FIELD_CONFIDENCE`).
  - Omit `priority` if below threshold or if it matches `req.priority`.
  - Omit any `detail_fields` item if below threshold or if it matches `req.details[field]`.
- **Link confidence threshold**: `0.55` (`MIN_LINK_CONFIDENCE`).
  - Keep candidates where winning choice != `"none"` and `confidence >= 0.55`.
  - Sort `linked_tickets` by `confidence DESC`, then `ticket_key ASC`, capped at `5` items.

```rust
/// Suggested value and confidence for a single scalar field.
pub struct FieldSuggestion {
    pub value: String,
    pub confidence: f64,
}

/// Suggested value and confidence for a type-specific `details` field.
pub struct DetailFieldSuggestion {
    pub field: String,
    pub value: String,
    pub confidence: f64,
}

/// Suggested linked ticket candidate with proposed `LinkType` and confidence.
pub struct LinkedTicketSuggestion {
    pub ticket_id: Uuid,
    pub ticket_key: String,
    pub title: String,
    pub ticket_type: TicketType,
    pub status: String,
    pub link_type: LinkType,
    pub confidence: f64,
}

/// Response returned by `POST /api/v1/tickets/{id}/suggestions`.
pub struct TicketSuggestionsResponse {
    pub enabled: bool,
    pub priority: Option<FieldSuggestion>,
    pub detail_fields: Vec<DetailFieldSuggestion>,
    pub linked_tickets: Vec<LinkedTicketSuggestion>,
}
```

## 5. Frontend Design (`web/src/ops/`)

### 5.1 OpenAPI & API Client Sync
1. Export updated `crates/kinet-api/openapi.json` via `cargo run --bin export_openapi`.
2. Regenerate `web/src/generated/api/` via `npm run generate:api` in `web/`.
3. Export matching TypeScript types (or re-export from generated types) in `web/src/shared/types.ts` (never importing anything from `ops/`).

### 5.2 `useTicketSuggestions` Hook (`web/src/ops/hooks/useTicketSuggestions.ts`)

Inputs:
- `ticket: TicketRecord | null`
- `titleDraft: string`
- `descriptionDraft: string`
- `detailsDraft: Record<string, string>`
- `links: TicketLinkRecord[]`
- `readOnly: boolean`

Behavior:
- **Session-level disabled cache**: Module-level `let decisionSuggestionsDisabled = false` (with an exported `resetDecisionSuggestionsCacheForTests()` helper). Once any response returns `enabled: false`, no further network calls are issued for the remainder of the session, and the hook immediately returns empty suggestions.
- **Triggering & Debounce**:
  - Skips fetching when `readOnly`, `!ticket`, `decisionSuggestionsDisabled`, or both `titleDraft.trim()` and `descriptionDraft.trim()` are empty.
  - On `ticket.id` change (ticket opened / tab switched): fetches immediately (`0ms` delay) using the ticket's title/description/details and existing linked peer IDs.
  - On subsequent edits to `titleDraft` or `descriptionDraft` for the same `ticket.id`: debounces by `600ms`.
  - Deduplicates identical request payloads (if title + description + ticket_type + details relevant fields haven't changed since the last completed request for this ticket, do not re-fetch).
- **Cancellation**: Every scheduled fetch uses an `AbortController`; cleanup aborts any in-flight request when `ticket.id` changes, drafts change, or the component unmounts.
- **Error Handling**: `AbortError` is ignored; network or HTTP 5xx errors clear loading state silently without displaying disruptive alerts or blocking editing.
- **Live Filtering & Dismiss Tracking**:
  - Maintains `dismissedKeys` per `ticket.id` (e.g., `priority:urgent`, `detail:severity:sev1`, `link:<targetId>:<linkType>`).
  - Filters returned suggestions live against:
    - `ticket.priority` (hide priority suggestion if `suggestion.value === ticket.priority`)
    - `ticket.details[field]` (hide detail field suggestion if it equals current persisted value)
    - `links` (hide linked ticket suggestion if `ticket_id` is already linked to `ticket.id` in either direction)
    - `dismissedKeys` for the active ticket.

### 5.3 Inline Accept & Dismiss UI (`TicketDetail.tsx` & `TicketDetailsFields.tsx`)

Create a reusable `SuggestionChip` component (`web/src/ops/components/SuggestionChip.tsx`) styled via CSS tokens in `web/src/styles.css`:
- Renders a compact inline banner/chip with:
  - Text label `Suggested: <Formatted Value>` and confidence badge `<Math.round(confidence * 100)>%` (does not rely on color alone).
  - **Accept** button (`aria-label="Accept suggested <field> <value>"`).
  - **Dismiss** button (`aria-label="Dismiss suggested <field> <value>"`).

Integration points in `TicketDetail.tsx`:
1. **Priority field**: Renders `SuggestionChip` right below the Priority `<select>` when a priority suggestion is visible. Clicking **Accept** calls `updateTicketOptimistic(db, currentTicket.id, { priority })`.
2. **Type-specific detail fields (`TicketDetailsFields.tsx`)**: Pass optional `suggestions?: Record<string, FieldSuggestion>`, `onAcceptSuggestion?: (field: string, value: string) => void`, and `onDismissSuggestion?: (field: string, value: string) => void`.
   - Clicking **Accept** updates `detailsDraft` for that field AND calls `updateTicketOptimistic(db, currentTicket.id, { details: { ...currentTicket.details, [field]: value } })` so the change persists optimistically immediately without losing other unsaved detail draft edits.
3. **Linked Tickets section**: When `linkedTicketSuggestions.length > 0` and `!readOnly`, renders a compact "Suggested Links" list above the "Add Link" form. Each row displays:
   - Proposed `link_type` badge (`formatSnakeLabel(item.link_type)`), `ticket_key`, `title`, status pill, and confidence `%` badge.
   - **Accept** button calling `addLinkOptimistic(db, { source_ticket_id: currentTicket.id, target_ticket_id: item.ticket_id, link_type: item.link_type, created_by: currentUserId })`.
   - **Dismiss** button hiding that candidate suggestion.

All buttons are disabled when `readOnly` (and the entire suggestion UI is omitted when `readOnly` or when no suggestions exist).

## 6. Verification & Test Plan

### Backend (`crates/kinet-api`)
- **Unit tests**:
  - `config.rs`: provider preset resolution (`jev`, `microsoft`, `gemini`), URL/model auto-inference, explicit overrides, disabled when unset, timeout bounds, secret redaction in `Debug`.
  - `decision/client.rs`: request JSON serialization (`state` vs `input`, auth header formatting for `Authorization`, `api-key`, `x-goog-api-key`), tolerant response parsing across Jev/Microsoft/Gemini answer shapes, unknown-choice filtering, `NaN`/out-of-range clamping.
  - `tickets/suggestions.rs`: relative time formatting, candidate context formatting, question set per `TicketType`, confidence threshold filtering & sorting.
  - `openapi.rs`: includes `/api/v1/tickets/{id}/suggestions` in expected paths.
- **Integration tests (`crates/kinet-api/tests/suggestions.rs`)**:
  - Spin up an in-process mock HTTP Decision API server via `axum` + `TcpListener::bind("127.0.0.1:0")`.
  - Verify `401` unauthenticated, `403` requester, `200` operator & admin.
  - Verify `enabled: false` when Decision API is unconfigured.
  - Verify full request/response round-trip for Jev (`Bearer` + `state`), Microsoft Decision 1.1 (`api-key` + `state`), and Gemini Decision 1 (`x-goog-api-key` + `input`).
  - Verify PostgreSQL candidate pre-filtering excludes self, archived tickets, and already-linked tickets, and surfaces same-service / text-similar tickets.
  - Verify `504` on upstream timeout and `502` on upstream 500 without leaking credentials.
- **Static checks**: `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test`.

### Frontend (`web/`)
- **Component tests (`web/src/ops/__tests__/ticket-suggestions.test.tsx`)**:
  - Automatic request on Ticket Detail mount and debounced request on title/description edit.
  - `AbortController` cancellation on rapid typing and ticket switch.
  - One-click **Accept** for Priority, Incident `severity` (type-specific field), and Linked Ticket calls optimistic SQLite mutations (`updateTicketOptimistic` / `addLinkOptimistic`).
  - **Dismiss** hides suggestion and suppresses reappearance for the same value.
  - Suggestions matching current field values or already-linked tickets are automatically hidden.
  - Graceful disabled state (`enabled: false`) renders no suggestion UI and suppresses further requests.
  - Graceful upstream error handling does not block form editing.
- **Existing tests & build**: `npm run build` followed by `npm test -- --run` (including `bundle-isolation.test.ts`).

## 7. Left to the Builder
- Exact wording of Jev question `instructions` and `criteria` descriptions (keep concise, clear ITSM terminology).
- Exact CSS spacing/color refinements within existing `web/src/styles.css` tokens so suggestion chips align cleanly with `.ops-field` and `.ops-link-row`.
- Exact helper decomposition inside `crates/kinet-api/src/decision/` and `web/src/ops/hooks/useTicketSuggestions.ts`.
