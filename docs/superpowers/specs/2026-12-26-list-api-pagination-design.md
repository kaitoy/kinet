# Pagination, Filtering and Sorting for List APIs

**Date:** 2026-12-26

## Intent

Seven list endpoints return every row or a fixed 200, and three paged ones (`tickets/search`,
`users`, `schema/audit-logs`) have their own filter and sort parameters. Make paging, filtering and
sorting work the same way in all of them and in every list endpoint added from now on.

Out of scope: comments and attachments embedded in ticket details, the `/schema` bundles, and
notification preferences (a fixed set).

## Contract

- `limit` (1 to 1000, default 20) and `offset` (0 or more, default 0).
- `s=-created_at,name`: sort fields, `-` for descending. `id` always breaks ties.
- `q=field:op:value`, repeatable and combined with AND. Operators: `eq`, `ne`, `lt`, `lte`, `gt`,
  `gte`, `like` (case-insensitive substring), `in` (comma-separated).
- Field names are `snake_case`. An unknown parameter, field, operator or malformed value is a `400`.
- Response `data`: `{ items, total, limit, offset }`; `total` counts the filtered rows.

## Endpoints

| Endpoint | Fields | Default order |
|---|---|---|
| `portal/tickets` | `id`, `ticket_key`, `title`, `ticket_type`, `status`, `priority`, `created_at`, `updated_at` | `-created_at` |
| `portal/tickets/{id}/participants` | `id`, `email`, `created_at` | `created_at` |
| `user-groups` | `id`, `name`, `slug`, `is_active` | `name` |
| `ticket-queues` | `id`, `name`, `group_id`, `display_order`, `is_active` | `display_order,name` |
| `platform/tenants` | `id`, `slug`, `display_name`, `is_active`, `user_count`, `created_at` | `display_name` |
| `platform/tenants/{id}/users` | `id`, `display_name`, `email`, `name_or_email`, `role`, `is_active` | `display_name` |
| `users` | `id`, `display_name`, `email`, `name_or_email`, `role`, `is_active`, `created_at`, `updated_at` | `-created_at` |
| `schema/audit-logs` | `id`, `action`, `entity_type`, `actor`, `created_at` | `-created_at` |
| `tickets/search` | see below | `-updated_at` |
| `platform/impersonations` | `id`, `impersonator_name`, `target`, `tenant_name`, `started_at`, `ended_at`, `state` | `-started_at` |

`name_or_email` and `target` match the name and the email together. `state` is `ended`,
`in_progress` or `expired`. Fields with a fixed set of values (`role`, `entity_type`, `ticket_type`,
`state`) reject any other value.

### `tickets/search`

| Before | After |
|---|---|
| `q=text` | `q=text:like:…` (key, title or description) |
| `ticket_key`, `title`, `requester` | `q=<field>:like:…` |
| `ticket_type`, `status`, `priority` | `q=<field>:eq:…` |
| `assignee_id`, `assignee_group_id` | `q=<field>:eq:<uuid>` or `:eq:unassigned` |
| `include_archived=false` | `q=is_archived:eq:false` (archived tickets stay included by default) |
| `detail_filters={"key": …}` | `q=details.key:like:…` for text, number and date fields, `:eq:` for the others |
| `sort_by=detail:key` | `s=details.key` |

For a multi-select detail field, `eq` means "contains this option"; repeat it to require several.
Sorting keeps its current order: ticket keys by number, statuses and priorities by option order.

Breaking changes: five endpoints returned a bare array (the two `portal` ones already had `items`),
and the tenant user search changes from `q=text` to `q=name_or_email:like:text`. `tickets/search`,
`users` and `schema/audit-logs` drop their old parameters, default to 20 rows instead of 50, 25 and
50, and reject an out-of-range `limit` that two of them used to clamp. The API and the SPA ship
together, so there is no transition period; a tab left open during the upgrade needs a reload.

`tickets/{id}/audit-logs` already takes these parameters, plus `field`. Its bare array becomes the
same `{ items, total, limit, offset }`.

## UI

- The portal ticket list and the three platform tables get Previous / Next at 25 rows per page.
- Platform tables sort and filter in the API, because the browser only holds one page.
- Archive search, user management and the schema audit log look the same and send the new parameters.
- The participant list and the tenant switcher look the same and request `limit=1000`.

## Future endpoints

`AGENTS.md` states the contract. A unit test reads the OpenAPI document and fails for a list `GET`
without `limit`, `offset`, `s` and `q`. The only exemption is `notifications/preferences`, a fixed
set.

## Approaches

1. **Offset paging on the existing `parse_list_query`** (chosen): matches the six paged endpoints
   and gives totals.
2. Cursor paging: stable while rows are inserted, but unlike the other endpoints and without totals.
3. Paging only when `limit` is given: compatible, but leaves the default unbounded.
