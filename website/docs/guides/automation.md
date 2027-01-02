---
title: Automation rules
description: Assign, update, and comment on tickets automatically with rules that react to changes, comments, links, and tickets nobody touches.
---

# Automation rules

Automation rules take over routine work on tickets, such as assigning new Incidents to the right team or closing inquiries that nobody answers. Each rule says **when** it runs, **if** which conditions match, and what it **then** does. Administrators manage rules under **Administration → Automation Rules** (`AUT`).

## Creating a rule {#creating-a-rule}

Click **New Rule** and set:

- **Name**: Shown in the history of the tickets that the rule changes. Requesters do not see it.
- **Description**: What the rule is for (optional).
- **When**: What sets the rule off.
- **If all of these match**: [Conditions](#conditions). Without any, the rule applies to every ticket.
- **Then**: [Actions](#actions), at least one.

[Test the rule](#testing) on a ticket, then click **Save Rule**. It applies from then on. Existing tickets are not changed until something happens to them that sets the rule off. Rules for [tickets that stay in a status](#idle) are the exception.

| When | Runs after |
|---|---|
| **A ticket is created** | A new ticket from the workbench, the portal, the API, or an alert |
| **A ticket is changed** | Any change of a field, including the status |
| **The status changes** | A change of the status only, including reopening |
| **A comment is added** | A new comment, public or internal |
| **A link is added** | A new link to another ticket. The rule looks at the ticket the link was added on |
| **A ticket stays in a status** | A time without progress, see [below](#idle) |

### Tickets that stay in a status {#idle}

With **A ticket stays in a status**, a rule runs when nothing has happened for a number of hours. Choose the status in a condition such as **Status** is `Answered`, and enter the hours (up to 8760, a year) under **For at least (hours)**.

- The time counts from the last change of the status or the last public comment of a requester, whichever is later. Comments by staff, internal comments, and other edits do not restart it.
- kinet looks for such tickets every five minutes. Archived tickets are left alone.
- The rule runs once. It runs again only after the status has changed or a requester has commented, and the time has passed once more. If it failed or there was nothing to change, it also tries again after you save the rule.

Tickets that are overdue when you save or enable the rule are included. kinet tells you how many there are and asks for confirmation first.

### Conditions {#conditions}

A condition compares a field of the ticket with one or more values. All conditions have to match. For alternatives, choose several values in one condition, or create several rules.

| Field | Comparisons |
|---|---|
| **Ticket type**, **Status**, **Priority**, **Assignee**, **Group** | is, is not, is empty, is not empty |
| **Requester email domain** (such as `example.com`), **Title**, **Description** | the same, and contains |
| Your own [ticket fields](./administration.md#ticket-fields-customization) | the same; **contains** for text fields |
| **Comment author** (**Requester** or **Staff**), **Comment visibility** | Only with **A comment is added** |

Upper and lower case do not matter. Enter several texts on separate lines; one of them has to match.

Conditions look at the ticket as it is when the rule runs. If someone changes the ticket again in the second before that, the newer values count.

### Actions {#actions}

- **Add Field Change**: Sets the status, priority, assignee, group, or one of your ticket fields, or clears it. All field changes of a rule are made together.
- **Add Comment**: Adds an internal or public comment after the field changes. Requesters see public comments, with **Automation** as the author.
- **Add Linked Ticket Update**: Changes the status of linked tickets, comments on them, or both. You can limit it to certain ticket types and links; the direction of the link does not matter. Closed tickets are left alone, and one rule changes at most 100 linked tickets.
- **Add Notification**: Sends a message to operators, administrators, or user groups, in the app and by email according to their [preferences](./notifications.md).

In comments and messages, `{{ticket_key}}` and `{{title}}` stand for the key and title of the ticket that the rule runs on. Keep in mind that requesters can read public comments when you add the title to a linked ticket. A comment that gets longer than 20,000 characters this way is cut off.

Rules follow the same checks as people. For example, a rule cannot move a ticket past a pending [approval](./approvals.md), and its changes send the usual [notifications](./notifications.md). If one action is refused, the rule changes nothing. Linked tickets are the exception: one that refuses the update stays as it is, and the others are still updated.

## Testing a rule {#testing}

Enter a ticket key under **Test on a ticket** and click **Test**. kinet shows which conditions match and what the rule would do to this ticket now. Nothing is changed and nobody is notified. Test again after editing; you do not need to save first.

When you test a rule for comments, its conditions look at the latest comment of the ticket. For tickets that stay in a status, the test does not check the time.

## Order and chains {#order}

Rules run from top to bottom, one or two seconds after the change (or within five minutes, for tickets that stay in a status). Use the arrows to move a rule. Each rule sees what the ones above it changed.

The changes of a rule can set off other rules. To keep rules from setting each other off forever, each rule runs at most once per ticket after a change by a person or an integration, and at most five rules follow one another. A rule also updates each linked ticket only once, and leaves out tickets that it has already run on.

Switch a rule off to pause it. A tenant can have up to 100 rules.

If another administrator has changed a rule since you opened it, your change is refused and the list shows the newer rule. Cancel the form if it is open, and start again from there.

## Seeing what rules did {#history}

- **On a ticket**: Comments by rules carry an **Automation** badge. The [audit history](./tickets.md#inspecting-audit-history) also names the rule, even after it has been deleted.
- **Recent Runs**, below the rules, lists every rule whose conditions matched in the last 90 days:

| Result | Meaning |
|---|---|
| **Applied** | The rule changed the ticket |
| **Skipped** | There was nothing to change, or the rule had already run for the same change |
| **Failed** | An action was refused. **Details** says why, and nothing was changed |

Deleting a rule also deletes its runs from this list.

If a rule refers to a status, field, user, or group that was removed or deactivated, its action fails. Edit the rule to fix it. Until then, you can only switch it off.

## Recipes {#recipes}

**Close answered inquiries after three days**

- When: **A ticket stays in a status**, for at least `72` hours
- If: **Ticket type** is `Inquiry`; **Status** is `Answered`
- Then: set **Status** to `Closed`, add the public comment `We have not heard back from you, so we are closing this inquiry. Open a new one if you still need help.`

**Tell everyone affected when a problem is resolved**

- When: **The status changes**
- If: **Ticket type** is `Problem`; **Status** is `Resolved`
- Then: update linked tickets of type `Incident` with the internal comment `{{ticket_key}} ({{title}}) is resolved. Please check whether this incident is, too.`

**Alert the on-call group about severe incidents**

- When: **A ticket is created**
- If: **Ticket type** is `Incident`; **Severity** is `Sev1`
- Then: notify the group with `{{ticket_key}}: {{title}}`

**Send VPN problems to the network team**

- When: **A ticket is created**
- If: **Ticket type** is `Incident`; **Title** contains `vpn`
- Then: set **Group** to your network team, add the internal comment `Routed by keyword.`

**Raise severe incidents**

- When: **A ticket is changed**
- If: **Ticket type** is `Incident`; **Severity** is `Sev1`; **Priority** is not `Urgent`
- Then: set **Priority** to `Urgent`

**Resume an inquiry when the requester replies**

- When: **A comment is added**
- If: **Status** is `Answered`; **Comment author** is `Requester`
- Then: set **Status** to `In Progress`

**Send a partner's tickets to one person**

- When: **A ticket is created**
- If: **Requester email domain** is `partner.example`
- Then: set **Assignee**
