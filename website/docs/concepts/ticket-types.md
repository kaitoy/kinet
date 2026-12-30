---
title: Ticket types & workflows
description: The six ITSM ticket types, default status workflows, priorities, detail fields, link types, and comment visibility rules.
---

# Ticket types & workflows

kinet models six standard ITSM ticket types. Every ticket receives a human-readable, type-prefixed key (such as `INC-000142`), a lifecycle status, a priority, optional type-specific detail fields, cross-ticket links, and a comment thread.

## Six ITSM ticket types

| Ticket Type | Prefix | Initial Status | Default Open Statuses | Default Closed Statuses | Default Reopen Target | Portal Access |
|---|---|---|---|---|---|---|
| **Incident** | `INC-` | `New` | `New`, `Triaged`, `In Progress`, `Mitigated`, `Resolved` | `Closed`, `Cancelled` | `In Progress` | Operators only |
| **Change Request** | `CHG-` | `Draft` | `Draft`, `Submitted`, `Scheduled`, `In Progress`, `Completed` | `Closed`, `Rolled Back`, `Cancelled` | `Draft` | Operators only |
| **Inquiry** | `INQ-` | `New` | `New`, `In Progress`, `Waiting on Requester`, `Answered` | `Closed`, `Cancelled` | `In Progress` | Operators & Requesters |
| **Problem** | `PRB-` | `New` | `New`, `Investigating`, `Root Cause Identified`, `Known Error`, `Resolved` | `Closed`, `Cancelled` | `Investigating` | Operators only |
| **Release** | `REL-` | `Planned` | `Planned`, `Building`, `Ready`, `Deploying`, `Deployed` | `Closed`, `Rolled Back`, `Cancelled` | `Planned` | Operators only |
| **Request** | `REQ-` | `New` | `New`, `Triaged`, `In Progress`, `Waiting on Requester`, `Fulfilled` | `Closed`, `Rejected`, `Cancelled` | `In Progress` | Operators & Requesters |

### Status transitions and lifecycle rules

- **Flexible operator transitions**: Operators can move a ticket to any active status configured for its ticket type.
- **Approval gates**: On Change Requests and Requests, [approval policies](../guides/approvals.md) can block statuses until the ticket is approved, and move it on afterwards. Reopening a ticket that was never approved returns it to its initial status.
- **Closing a ticket**: Moving a ticket to any closed status records its `Closed` timestamp. After the configured retention window (default 90 days), the ticket becomes eligible for archiving (see [Sync, conflicts & archiving](./sync-and-conflicts.md#90-day-archive-lifecycle)).
- **Reopening a ticket**: Clicking **Reopen Ticket** clears the closed timestamp, moves the ticket to the type's configured **Reopen Target** status, and restores archived tickets back into active sync.
- **Automatic resume from Requester Portal**: When a requester replies to an **Inquiry** or **Request** that is in `Waiting on Requester` status, kinet automatically moves the ticket back to `In Progress` so it reappears in active operator triage.
- **Runtime customization**: Administrators can add, rename, reorder, or deactivate statuses per ticket type under **Administration → Ticket Fields** (see [Administration](../guides/administration.md#ticket-fields-customization)).

```mermaid
flowchart LR
  Initial["Initial status\n(New / Draft / Planned)"] --> Active["Active statuses\n(In Progress / Investigating / ...)"]
  Active --> Waiting["Waiting on Requester\n(Inquiry / Request)"]
  Waiting -->|"Requester replies"| Active
  Active --> Resolved["Completion status\n(Resolved / Answered / Fulfilled / ...)"]
  Resolved --> Closed["Closed status\n(Closed / Cancelled / ...)"]
  Closed -->|"Reopen Ticket"| Reopen["Reopen Target status"]
  Closed -->|"After 90 days"| Archived["Archived\n(PostgreSQL full-history search)"]
  Archived -->|"Reopen Ticket"| Reopen
```

## Priorities

All ticket types share a global **Priority** field with four default levels:

| Priority | Intended Use |
|---|---|
| **Urgent** | Service outage, critical security issue, or severe business disruption |
| **High** | Major degradation or time-sensitive operational blocker |
| **Medium** | Standard operational work (default for new tickets) |
| **Low** | Minor issues, routine questions, or non-urgent requests |

Administrators can add or customize priority options in **Administration → Ticket Fields** under the **Global** scope.

## Default type-specific detail fields

Each ticket type ships with tailored detail fields that appear in the **`<Type> Details`** section of the ticket form and detail view:

| Ticket Type | Default Detail Fields | Visible in Requester Portal |
|---|---|---|
| **Incident** | Severity (`Sev1`–`Sev4`), Impact, Affected Service, Detected At, Mitigated At, Resolved At | No |
| **Change Request** | Change Type (`Standard`, `Normal`, `Emergency`), Risk Level (`Low`, `Medium`, `High`), Planned Start At, Planned End At, Rollback Plan | No |
| **Inquiry** | Category, Channel (`Portal`, `Email`, `Chat`, `Phone`) | Yes |
| **Problem** | Affected Service, Root Cause, Workaround | No |
| **Release** | Version Tag, Environment, Planned Release At, Released At, Release Notes | No |
| **Request** | Request Category, Target System, Requested Due At | Yes |

Administrators can extend any ticket type (or the Global scope) with additional custom fields of type Text, Long Text, Single Select, Multi Select, Number, Date / Time, or Boolean.

## Cross-ticket traceability links

Operators can link tickets together using five directed relationship types:

| Link Type | Typical Usage |
|---|---|
| **Caused By** | Link an **Incident** to the **Change Request** or **Problem** that caused it |
| **Resolved By** | Link an **Incident** or **Problem** to the **Change Request** or **Release** that fixed it |
| **Included In** | Link a **Change Request** to the **Release** carrying it |
| **Duplicates** | Link a duplicate ticket to the primary tracking ticket |
| **Related To** | General cross-reference between any two tickets |

Self-links and duplicate links with the same source, target, and link type are prevented automatically.

## Comment visibility

Every comment has one of two visibility levels:

- **Public**: Visible to operators and to the ticket's requester in the Requester Portal.
- **Internal**: Operator-only note marked with a lock badge and excluded from Requester Portal queries at the database level.

:::important
Comment visibility is **immutable**. Once posted, a Public comment cannot be changed to Internal, and an Internal note cannot be exposed as Public. Authors can still edit the text of their own comments in the Operator Workbench.
:::
