---
title: Approvals
description: Require approval of Change Requests and Requests with policies, multi-step sign-off, quorum rules, and portal approvers.
---

# Approvals

Approvals hold a **Change Request** or **Request** back until the right people have agreed to it: a change advisory board (CAB), a service owner, or a manager without operator access. kinet enforces them on the server, whichever way a ticket's status is changed.

## How it works

1. An administrator creates an [approval policy](#policies), for example "Normal changes need the CAB before they are scheduled".
2. When a matching ticket enters the policy's request status (such as `Submitted`), kinet adds an approval step to it and notifies the approvers.
3. Until the step is approved, the ticket cannot move to any of the blocked statuses.
4. The ticket moves on by itself once every step is approved, or back when one is rejected, if the policy says so.

If several policies match, the ticket gets one step for each. Steps run in ascending **Step order**: approvers of step 2 are asked only after step 1 is approved. Steps with the same number run side by side.

## Approving or rejecting {#approving-or-rejecting}

- **Operators and administrators**: Tickets waiting for you are listed under **Views → Pending My Approval** (`APR`) in the Operator Workbench. Open a ticket and use the **Approvals** card in the **Overview** tab.
- **Requesters**: Click **My Approvals** in the [Requester Portal](./requester-portal.md#my-approvals).

Click **Approve**, or enter a comment and click **Reject**. Rejecting always needs a comment. You can vote once per step, and a vote cannot be taken back. Only the approvers of a step can vote on it; if you requested the ticket yourself and are one of its approvers, you may vote too.

Votes go straight to the server, so you need to be online.

| Required approvals | The step is approved | The step is rejected |
|---|---|---|
| **Any approver** | After the first approval | When everyone has rejected it |
| **All approvers** | When everyone has approved | At the first rejection |
| **Minimum number** | After that many approvals | When too few approvers are left to reach it |

When a step is rejected, the remaining steps that come from policies are cancelled. Moving the ticket back to the request status starts a new round. Steps [added by hand](#adding-a-step-by-hand) stay pending and still have to be approved.

## Editing an approved ticket {#editing-an-approved-ticket}

An approval covers what the approvers saw. Changing the **title**, **description**, or **details** after someone has approved voids the approvals. If the ticket is already in a blocked status, including `In Progress`, it returns to the request status and the approvers are asked again. With policies in several stages, it returns to the first stage whose approval was voided.

If you edit a closed ticket, for example to record the outcome, it keeps its approvals while it is closed. Reopening it voids them.

The ticket view shows a notice before you edit such a ticket, and the ticket list refuses inline edits of its title and details. Changing the assignee, group, or priority, commenting, and attaching files do not affect approvals, so record progress in comments.

## Adding a step by hand {#adding-a-step-by-hand}

Operators can ask for an extra sign-off on any open Change Request or Request:

1. Click **Add Approval** in the **Approvals** card.
2. Enter a **Title** and choose the approvers, the required approvals, and the statuses to block.
3. Click **Request Approval**.

The step runs after the existing ones. Operators can change its approvers or cancel it. Otherwise it stays in force until it is approved, even when another step is rejected or the ticket is closed and reopened. Nobody can vote while the ticket is closed. Steps that come from a policy can be changed by administrators only, for example when an approver has left.

Cancelling a policy's step does not let the ticket pass. Move the ticket out of the request status and back to ask again.

## Emergency override {#emergency-override}

When a Change Request with **Change Type** `Emergency` cannot wait, an administrator can click **Emergency Override** and enter a reason. All open steps are marked **Overridden** and the ticket can move on. If another approval becomes necessary later, override again. If the change type is changed afterwards, the override is void and approval is required again.

Every request, vote, cancellation, and override is recorded in the ticket's [audit history](./tickets.md#inspecting-audit-history).

## Approval policies {#policies}

Administrators manage policies under **Administration → Approval Policies** (`POL`). Click **New Policy** and set:

- **Name**: Shown to approvers as the title of the step.
- **Ticket type**: **Change Request** or **Request**.
- **Step order**: The position among the ticket's steps.
- **Applies when**: Conditions on detail fields, such as **Change Type** is `Normal`. All of them must match. Text is compared without regard to case. Without conditions, the policy applies to every ticket of the type.
- **Request approval in**: Entering this status requests the approval.
- **When approved, move to** / **When rejected, move to**: Where the ticket goes by itself, or **Do not move**. Tickets that someone has moved in the meantime stay where they are. With several steps, the policy with the highest step order decides where an approved ticket goes.
- **Blocked until approved**: Statuses the ticket cannot enter without approval. Select every later status, so that none can be skipped to.
- **Approvers**: Any active users, including requesters, and user groups. A group stands for its members at the time approval is requested. Members of a deactivated group are not asked.
- **Required approvals**: See [Approving or rejecting](#approving-or-rejecting).

Policies apply from the moment they are saved:

- Open tickets already in a blocked status can carry on. Closed tickets that were never approved need approval once they are reopened.
- Tickets waiting in the request status must leave it and return to request the approval. If an edit of a ticket's details makes a policy match there, the approval is requested right away.
- Editing, deactivating, or deleting a policy does not change steps that were already added.
- Statuses that an active policy uses cannot be deactivated or deleted. Change or deactivate the policy first.
- Detail fields and options in the conditions of an active policy cannot be deleted. They can be deactivated, but the policy then no longer applies to new tickets, because the value cannot be chosen for them.

:::tip Let portal approvers see what they approve
Approvers in the portal see the title, description, and requester, plus the detail fields marked **Requester-visible**. The built-in Change Request fields, such as **Risk Level** and **Rollback Plan**, are hidden by default. Make them visible under [Administration → Ticket Fields](./administration.md#ticket-fields-customization) if requesters approve changes.
:::
