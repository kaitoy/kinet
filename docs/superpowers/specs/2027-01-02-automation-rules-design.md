# Ticket Automation Rules

**Issue:** #33

## Goal

Admins configure rules (`when <trigger> if <conditions> then <actions>`) that assign tickets, close stale inquiries and pass updates on to linked tickets. SLA triggers (#26) and webhooks (#42) stay out of scope, because neither feature exists yet.

Delivered in two pull requests: first the event-driven rules with their API, screen and manual; then the time-based trigger, actions on linked tickets and the notification action.

## When rules run (decided with the user)

1. **Inside the request that changed the ticket:** immediate, but a slow or failing rule affects the person who saves, and every write path needs the same hook.
2. **From a queue, shortly afterwards (selected):** the change and its queue entry commit together, a worker applies the rules one or two seconds later, and a rule cannot break the change that set it off.

## Design

- **Source of events:** `insert_ticket_audit_log` also writes an `automation_events` row if the tenant has an enabled rule with a matching trigger. Ticket, comment and link changes from the workbench, portal, REST API, MCP and alerts all go through it. The event refers to the audit log entry, which tells what happened and who did it.
- **Worker:** every API instance runs one. Each event is one transaction under `pg_try_advisory_xact_lock`, so only one instance works at a time, and a crash leaves the event in the queue. The event is deleted in the same transaction that stores the changes, so it is applied exactly once.
- **Isolation of rules:** each rule runs in a savepoint. What the domain rules refuse is logged as `failed` and the next rule runs. Database errors roll back the event, which is tried up to five times.
- **Order:** by `execution_order`. Every rule sees the ticket as the rules before it left it.
- **Conditions:** up to 20, all of which must match; alternatives are several values of one condition, or several rules. They look at the ticket as it is when the rule runs, not as it was at the event: acting on an outdated status would undo newer work.
- **Actions:** all field changes of a rule form one edit, followed by its comments. They go through `apply_ops`, so validation, approval gates, audit logs and notifications are those of a manual edit. Approvals cannot be bypassed.
- **Loops:** every event knows the change by a person or an integration that started it all (`cascade_id`) and how many rules lie in between (`depth`). Within one cascade, a rule runs at most once per ticket, and nothing runs beyond depth 5. Limiting the depth alone would still allow n^5 runs of n rules that set each other off. The transaction-local setting `kinet.automation` passes rule, cascade and depth to `insert_ticket_audit_log`.
- **Actor:** one service account named "Automation" per tenant, since requesters see comment authors and should not see rule names. Audit log entries carry `automation_rule_id` and `automation_rule_name`; the name stays after the rule is deleted.
- **Execution log:** `matched`, `skipped` (the conditions match, but the rule already ran in the cascade or there was nothing to change) and `failed`. Rules whose conditions do not match are not logged (decided with the user), since that would add events × rules rows. Kept for 90 days.
- **Dry run:** executes the rule on a ticket in a transaction and rolls it back, so its result includes approval gates and validation. Comment conditions look at the latest comment.
- **Validation:** an enabled rule may only refer to statuses, fields, users and groups that exist. A disabled one may be outdated, so that it can always be switched off.

## Second pull request

- **Trigger `status_idle`:** the clock starts at the later of the last status change and the last public comment of a requester. A condition has to name the status, which also keeps the search small. Every instance searches every five minutes, and each ticket is checked again under the worker's lock, so a reply in between counts and two instances do not both act.
- **Once per stay:** `automation_idle_runs` holds the last run per rule and ticket. The execution log cannot serve for this, as it is cleaned after 90 days. Saving the rule forgets runs that failed or had nothing to do, since the admin may just have fixed the rule.
- **Backlog (decided with the user):** rules also apply to tickets that are overdue when the rule is enabled. `count-idle` tells their number, and the screen asks for confirmation first.
- **Linked tickets:** open ones in either direction, limited by type and link, at most 100, always in the same order. Unlike the other actions, each has its own savepoint: one Change Request that still needs approval should not keep ten Incidents from being updated. Within one cascade, a rule updates a linked ticket at most once, and not at all if it has run on it. Otherwise, a comment passed on to 100 tickets could come back 100 times. All linked tickets are locked before the first rule runs, because sending emails locks the tenant's email quota, for which people who save one of these tickets wait, too.
- **Notifications:** a new type `automation_alert` for operators and admins. Its texts do not name the rule, like the texts of comments.
- **Placeholders:** `{{ticket_key}}` and `{{title}}` only. A comment on a linked ticket makes no sense without saying where it comes from.
