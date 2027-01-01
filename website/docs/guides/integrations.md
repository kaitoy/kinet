---
title: API keys and integrations
description: Let scripts work with kinet tickets through scoped API keys, and let Prometheus Alertmanager, Grafana, Datadog, and other tools open Incidents.
---

# API keys and integrations

Scripts and monitoring tools call the kinet REST API with an **API key** instead of signing in. Scripts use [keys with scopes](#api-keys). Monitoring tools use [alert integrations](#alerts), which open `Incident` tickets. Administrators manage both under **Administration → API Keys & Alerts** (`API`).

## Managing API keys {#api-keys}

- **Create Key**: Enter a **Name**, choose at least one **scope**, and optionally a date after which the key stops working. kinet shows the key **once**. Copy it right away, because only a hash of it is stored.
- **Rotate**: Replaces the key with a new one, for example before it expires. The old key stops working at once. You can change the expiry at the same time. For a key that has already expired, enter a new date or select **Never expires**.
- **Revoke**: Ends a key for good.
- **History** lists who created, rotated, and revoked keys, and who changed alert integrations.

Each key shows its first characters, its expiry, and when it was last used (to the minute). You cannot create or rotate keys while a super admin impersonates your account.

Every key acts as its own **service account** with the key's name. Tickets, comments, and the ticket **History** show that name. Nobody can sign in as a service account, assign tickets to one, or make one an approver. It gets no notifications, and it does not count toward the user limit.

### Scopes {#scopes}

| Scope | Allows |
|---|---|
| `tickets:read` | Read the ticket schema; search and read tickets with their comments, links, watchers, and history |
| `tickets:write` | Create, update, reopen, and comment on tickets |
| `alerts:ingest` | Send alerts. Only keys of [alert integrations](#alerts) have it, and they have no other scope |

A key sees all tickets of its [tenant](../concepts/tenants.md), internal notes included, so give `tickets:read` only to tools that may see them. A key with only `tickets:write` gets back just the `id`, `ticket_key`, and `version` of a ticket it creates or changes. Everything outside its scopes answers `403`. An unknown, expired, or revoked key answers `401`. Keys cannot open the real-time sync that the Operator Workbench uses.

## Calling the API {#rest-api}

Send the key as a Bearer token. Create a ticket:

```bash
curl https://kinet.example.com/api/v1/tickets \
  -H "Authorization: Bearer $KINET_API_KEY" \
  -H "Content-Type: application/json" \
  -d '{ "ticket_type": "incident", "title": "Nightly backup failed", "priority": "high" }'
```

The response contains the `id`, `ticket_key`, and `version` of the ticket in `data`, and its other fields if the key has `tickets:read`. Without `requester_id` or `requester_email`, the service account is the requester.

Change it, and add a comment:

```bash
curl -X PATCH https://kinet.example.com/api/v1/tickets/$TICKET_ID \
  -H "Authorization: Bearer $KINET_API_KEY" \
  -H "Content-Type: application/json" \
  -d '{ "status": "in_progress", "expected_version": 1 }'

curl https://kinet.example.com/api/v1/tickets/$TICKET_ID/comments \
  -H "Authorization: Bearer $KINET_API_KEY" \
  -H "Content-Type: application/json" \
  -d '{ "body": "Retrying the backup.", "visibility": "internal" }'
```

With `expected_version`, the update is refused with `409` if someone changed the ticket since you read it. Without it, the update overwrites the current values. Required fields, ticket limits, [approvals](./approvals.md), and notifications work as in the Operator Workbench, and changes appear there at once.

Operators and administrators find every endpoint in the interactive API reference at `/api-doc`.

## Alert integrations {#alerts}

An alert integration lets a monitoring tool open `Incident` tickets. Create one on the **Alert Integrations** tab of **Administration → API Keys & Alerts**: enter a **Name**, choose the **Monitoring tool**, and click **Create**. kinet shows the address to send alerts to and an API key, once. The key can do nothing but send alerts. Rotate or revoke it on the **API Keys** tab; revoking it ends the integration.

### What an alert does {#alert-lifecycle}

| The tool reports | kinet |
|---|---|
| A new alert | Opens an Incident, with the integration as the requester |
| The same alert again | Counts it. If its severity changed, adds an internal comment |
| The alert as resolved | Adds an internal comment, changes the status, or does nothing, as configured |
| A resolved alert firing again while its Incident is open | Adds an internal comment |
| An alert whose Incident is closed | Opens a new Incident; the closed one stays closed |

kinet tells alerts apart by the **fingerprint** the tool sends. It never overwrites what people changed in a ticket, such as the priority. The Incident shows its alert with the fingerprint, the number of occurrences, and a link to the tool, and keeps them up to date while you have it open.

New Incidents have no assignee, so all operators are notified. Each alert opens its own Incident, even if the tool sends several in one message.

### Settings {#alert-settings}

Click **Edit** on an integration to change:

- **When an alert is resolved**: **Add an internal comment** (default), **Change the status** to one you choose, or **Do nothing**. If the chosen status is later deactivated, kinet adds a comment instead and notes the problem under **Recent Alerts**.
- **Severities**: The **Priority** and **Severity** of the Incident for each severity the tool reports. Upper and lower case do not matter. Severities that are not listed get the default priority and no severity.

kinet also fills in **Affected Service** and **Detected At**, unless you removed these fields.

### Recent Alerts {#recent-alerts}

**Recent Alerts** shows what became of each alert of the last 30 days and why any failed. Click a column header to sort or filter the list, for example by **Result**. An alert fails, for example, when your Incidents have a required custom field without a default value, or when the ticket limit is reached. kinet does not store what the tool sent, since it may contain secrets.

### Prometheus Alertmanager {#alertmanager}

Save the key in a file that only Alertmanager can read, and add a receiver:

```yaml
receivers:
  - name: kinet
    webhook_configs:
      - url: https://kinet.example.com/api/v1/integrations/alerts
        send_resolved: true
        http_config:
          authorization:
            credentials_file: /etc/alertmanager/kinet-api-key
```

kinet uses the `summary` and `description` annotations and the `severity` and `service` labels (`job` if there is no `service`).

### Grafana {#grafana}

Add a **Webhook** contact point with the address as **URL**. Under the optional settings, leave **Authentication Header Scheme** at `Bearer` and enter the key as **Authentication Header Credentials**. Annotations and labels are used as for Alertmanager.

### Datadog {#datadog}

In the **Webhooks** integration, add a webhook with the address as **URL**, this **Payload**:

```json
{
  "aggreg_key": "$AGGREG_KEY",
  "transition": "$ALERT_TRANSITION",
  "title": "$EVENT_TITLE",
  "message": "$TEXT_ONLY_MSG",
  "priority": "$ALERT_PRIORITY",
  "alert_type": "$ALERT_TYPE",
  "hostname": "$HOSTNAME",
  "tags": "$TAGS",
  "date": "$DATE",
  "link": "$LINK"
}
```

and these **Custom Headers**:

```json
{ "Authorization": "Bearer <key>" }
```

Then mention the webhook (`@webhook-<name>`) in your monitors. kinet uses the monitor's priority (`P1` to `P5`) as the severity, or the alert type if it has none, and the `service` tag or the host as the affected service.

### Other tools {#generic}

Choose **Generic JSON** for everything else, such as Zabbix or your own scripts:

```bash
curl https://kinet.example.com/api/v1/integrations/alerts \
  -H "Authorization: Bearer $KINET_API_KEY" \
  -H "Content-Type: application/json" \
  -d '{
    "fingerprint": "db-1/disk-full",
    "status": "firing",
    "title": "Disk full on db-1",
    "description": "/var is at 97 %",
    "severity": "critical",
    "service": "orders-db",
    "detected_at": "2027-01-01T09:00:00Z",
    "url": "https://monitoring.example.com/alerts/42"
  }'
```

Only `fingerprint` and, for firing alerts, `title` are required. `status` is `firing` (default) or `resolved`. To send several alerts at once, put them in an `alerts` array. The response says what became of each.

AWS CloudWatch sends alarms through SNS, which cannot send the key. Use a small Lambda function that turns the alarm into this format.
