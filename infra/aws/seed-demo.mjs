#!/usr/bin/env node
/**
 * Idempotent demo data seeder for kinet public demo environments.
 *
 * Uses only the public REST and PowerSync upload APIs so it can run both
 * locally against CloudFront (via seed.sh --demo-data) and on EC2 during the
 * daily reset (via demo-reset.sh against http://kinet-web).
 *
 * Required environment variables:
 *   KINET_WEB_URL
 *   KINET_ADMIN_EMAIL
 *   KINET_ADMIN_PASSWORD
 *   DEMO_OPERATOR_EMAIL
 *   DEMO_OPERATOR_PASSWORD
 *   DEMO_REQUESTER_EMAIL
 *   DEMO_REQUESTER_PASSWORD
 *
 * Optional environment variables:
 *   DEMO_OPERATOR_NAME  (default: "Demo Operator")
 *   DEMO_REQUESTER_NAME (default: "Demo Requester")
 */
import { randomBytes } from 'node:crypto';

const WEB_URL = requiredEnv('KINET_WEB_URL').replace(/\/+$/, '');
const ADMIN_EMAIL = requiredEnv('KINET_ADMIN_EMAIL');
const ADMIN_PASSWORD = requiredEnv('KINET_ADMIN_PASSWORD');
const DEMO_OPERATOR_EMAIL = requiredEnv('DEMO_OPERATOR_EMAIL');
const DEMO_OPERATOR_NAME = process.env.DEMO_OPERATOR_NAME?.trim() || 'Demo Operator';
const DEMO_OPERATOR_PASSWORD = requiredEnv('DEMO_OPERATOR_PASSWORD');
const DEMO_REQUESTER_EMAIL = requiredEnv('DEMO_REQUESTER_EMAIL');
const DEMO_REQUESTER_NAME = process.env.DEMO_REQUESTER_NAME?.trim() || 'Demo Requester';
const DEMO_REQUESTER_PASSWORD = requiredEnv('DEMO_REQUESTER_PASSWORD');

const MARKER_TITLE = 'Checkout API 502 errors during peak traffic';

let monotonicCounter = 0;
let lastTimestampMs = 0;

function requiredEnv(name) {
  const val = process.env[name]?.trim();
  if (!val) {
    throw new Error(`Missing required environment variable: ${name}`);
  }
  return val;
}

function uuidv7() {
  let now = Date.now();
  if (now <= lastTimestampMs) {
    monotonicCounter += 1;
    if (monotonicCounter > 0x0fff) {
      now = lastTimestampMs + 1;
      monotonicCounter = 0;
    }
  } else {
    lastTimestampMs = now;
    monotonicCounter = randomBytes(2).readUInt16BE(0) & 0x0fff;
  }

  const bytes = randomBytes(16);
  const tsHi = Math.floor(now / 0x10000);
  const tsLo = now & 0xffff;
  bytes.writeUInt32BE(tsHi >>> 0, 0);
  bytes.writeUInt16BE(tsLo, 4);
  bytes[6] = 0x70 | ((monotonicCounter >>> 8) & 0x0f);
  bytes[7] = monotonicCounter & 0xff;
  bytes[8] = (bytes[8] & 0x3f) | 0x80;

  const hex = bytes.toString('hex');
  return [
    hex.slice(0, 8),
    hex.slice(8, 12),
    hex.slice(12, 16),
    hex.slice(16, 20),
    hex.slice(20, 32),
  ].join('-');
}

async function requestJson(url, { method = 'GET', token, body } = {}) {
  const headers = { Accept: 'application/json' };
  if (token) {
    headers.Authorization = `Bearer ${token}`;
  }
  if (body !== undefined) {
    headers['Content-Type'] = 'application/json';
  }

  const res = await fetch(url, {
    method,
    headers,
    body: body !== undefined ? JSON.stringify(body) : undefined,
    signal: AbortSignal.timeout(15_000),
  });
  const text = await res.text();
  let json = null;
  if (text.length > 0) {
    try {
      json = JSON.parse(text);
    } catch {
      json = null;
    }
  }
  // kinet-api wraps JSON bodies in `{ meta, data, error }`: expose `data` on success, else `error`.
  if (json !== null) {
    json = res.ok ? json.data : json.error;
  }
  return { status: res.status, json, text };
}

async function login(email, password) {
  const res = await requestJson(`${WEB_URL}/api/v1/auth/login`, {
    method: 'POST',
    body: { tenant: 'default', email, password },
  });
  if (res.status !== 200 || !res.json?.access_token) {
    throw new Error(`Login failed for ${email} (status ${res.status}): ${res.text}`);
  }
  return res.json;
}

async function ensureUser(adminToken, { email, displayName, role, password }) {
  const normalized = email.trim().toLowerCase();
  const listRes = await requestJson(
    `${WEB_URL}/api/v1/users?q=email:eq:${encodeURIComponent(normalized)}&limit=50`,
    { token: adminToken },
  );
  if (listRes.status !== 200) {
    throw new Error(`GET /api/v1/users failed (${listRes.status}): ${listRes.text}`);
  }

  const existing = (listRes.json?.items ?? []).find(
    (u) => u.email.trim().toLowerCase() === normalized,
  );

  if (!existing) {
    const createRes = await requestJson(`${WEB_URL}/api/v1/users`, {
      method: 'POST',
      token: adminToken,
      body: {
        email: normalized,
        display_name: displayName,
        role,
        password,
      },
    });
    if (createRes.status !== 201 || !createRes.json?.id) {
      throw new Error(`POST /api/v1/users failed for ${normalized} (${createRes.status}): ${createRes.text}`);
    }
    console.log(`[seed-demo] Created ${role} user ${normalized} (${createRes.json.id})`);
    return createRes.json;
  }

  const patchRes = await requestJson(`${WEB_URL}/api/v1/users/${existing.id}`, {
    method: 'PATCH',
    token: adminToken,
    body: {
      display_name: displayName,
      role,
      is_active: true,
    },
  });
  if (patchRes.status !== 200) {
    throw new Error(`PATCH /api/v1/users/${existing.id} failed (${patchRes.status}): ${patchRes.text}`);
  }

  const resetRes = await requestJson(`${WEB_URL}/api/v1/users/${existing.id}/reset-password`, {
    method: 'POST',
    token: adminToken,
    body: { password },
  });
  if (resetRes.status !== 204) {
    throw new Error(
      `POST /api/v1/users/${existing.id}/reset-password failed (${resetRes.status}): ${resetRes.text}`,
    );
  }
  console.log(`[seed-demo] Updated & reset password for ${role} user ${normalized} (${existing.id})`);
  return patchRes.json;
}

async function uploadOps(token, ops) {
  const res = await requestJson(`${WEB_URL}/api/v1/sync/upload`, {
    method: 'POST',
    token,
    body: {
      request_id: uuidv7(),
      ops,
    },
  });
  if (res.status !== 200 || !res.json?.ok) {
    throw new Error(`POST /api/v1/sync/upload failed (${res.status}): ${res.text}`);
  }
  return res.json;
}

async function run() {
  console.log(`[seed-demo] Target: ${WEB_URL}`);

  // 1. Authenticate as administrator and ensure both public demo accounts exist
  const adminSession = await login(ADMIN_EMAIL, ADMIN_PASSWORD);
  const adminToken = adminSession.access_token;

  const operatorUser = await ensureUser(adminToken, {
    email: DEMO_OPERATOR_EMAIL,
    displayName: DEMO_OPERATOR_NAME,
    role: 'operator',
    password: DEMO_OPERATOR_PASSWORD,
  });

  const requesterUser = await ensureUser(adminToken, {
    email: DEMO_REQUESTER_EMAIL,
    displayName: DEMO_REQUESTER_NAME,
    role: 'requester',
    password: DEMO_REQUESTER_PASSWORD,
  });

  // 2. Check idempotency marker before creating demo tickets
  const searchRes = await requestJson(
    `${WEB_URL}/api/v1/tickets/search?q=title:like:${encodeURIComponent(MARKER_TITLE)}&limit=5`,
    { token: adminToken },
  );
  if (searchRes.status !== 200) {
    throw new Error(`GET /api/v1/tickets/search failed (${searchRes.status}): ${searchRes.text}`);
  }
  const alreadySeeded = (searchRes.json?.items ?? []).some(
    (item) => item.title === MARKER_TITLE,
  );
  if (alreadySeeded) {
    console.log('[seed-demo] Demo tickets already exist; skipping ticket seeding.');
    return;
  }

  // 3. Log in as Demo Operator to seed 12 realistic tickets across all 6 types
  const opSession = await login(DEMO_OPERATOR_EMAIL, DEMO_OPERATOR_PASSWORD);
  const opToken = opSession.access_token;

  const ids = {
    inc1: uuidv7(),
    inc2: uuidv7(),
    inc3: uuidv7(),
    chg1: uuidv7(),
    chg2: uuidv7(),
    prb1: uuidv7(),
    prb2: uuidv7(),
    rel1: uuidv7(),
    rel2: uuidv7(),
    req1: uuidv7(),
    req2: uuidv7(),
    inq1: uuidv7(),
  };

  const ticketOps = [
    // Incidents (3)
    {
      op: 'PUT',
      table: 'tickets',
      id: ids.inc1,
      data: {
        ticket_type: 'incident',
        title: MARKER_TITLE,
        description:
          'Edge gateway returned intermittent 502 Bad Gateway responses on POST /checkout during lunch-hour traffic spike.',
        status: 'in_progress',
        priority: 'urgent',
        requester_email: 'oncall-alerts@demo.kinet.invalid',
        requester_name: 'On-Call Monitoring',
        assignee_id: operatorUser.id,
        details: {
          severity: 'sev1',
          impact: 'Approximately 14% of checkout attempts failed over an 8-minute window.',
          affected_service: 'checkout-api',
          detected_at: '2026-12-10T03:12:00Z',
        },
      },
    },
    {
      op: 'PUT',
      table: 'tickets',
      id: ids.inc2,
      data: {
        ticket_type: 'incident',
        title: 'Delayed webhook delivery for invoice notifications',
        description:
          'Outbound billing webhooks queued behind a slow retry worker after a transient downstream timeout.',
        status: 'mitigated',
        priority: 'high',
        requester_email: 'billing-ops@demo.kinet.invalid',
        requester_name: 'Billing Operations',
        assignee_id: operatorUser.id,
        details: {
          severity: 'sev2',
          impact: 'Invoice emails delayed by up to 25 minutes.',
          affected_service: 'webhook-dispatcher',
          detected_at: '2026-12-09T14:20:00Z',
          mitigated_at: '2026-12-09T14:55:00Z',
        },
      },
    },
    {
      op: 'PUT',
      table: 'tickets',
      id: ids.inc3,
      data: {
        ticket_type: 'incident',
        title: 'Office Wi-Fi RADIUS authentication intermittent failures',
        description:
          'Secondary RADIUS replica fell out of sync after certificate renewal, causing periodic re-auth prompts on 4F.',
        status: 'resolved',
        priority: 'medium',
        requester_email: 'workplace-it@demo.kinet.invalid',
        requester_name: 'Workplace IT',
        assignee_id: operatorUser.id,
        details: {
          severity: 'sev3',
          impact: 'Users on 4F saw intermittent Wi-Fi reconnects.',
          affected_service: 'corp-wifi-radius',
          detected_at: '2026-12-08T01:10:00Z',
          mitigated_at: '2026-12-08T01:40:00Z',
          resolved_at: '2026-12-08T02:15:00Z',
        },
      },
    },

    // Change Requests (2)
    {
      op: 'PUT',
      table: 'tickets',
      id: ids.chg1,
      data: {
        ticket_type: 'change_request',
        title: 'Increase checkout-api connection pool and upstream keepalive timeout',
        description:
          'Raise PgBouncer pool size from 40 to 80 and align Nginx upstream keepalive timeout to prevent premature socket resets.',
        status: 'scheduled',
        priority: 'high',
        requester_email: 'platform-sre@demo.kinet.invalid',
        requester_name: 'Platform SRE',
        assignee_id: operatorUser.id,
        details: {
          change_type: 'emergency',
          risk_level: 'medium',
          planned_start_at: '2026-12-14T01:00:00Z',
          planned_end_at: '2026-12-14T01:45:00Z',
          rollback_plan:
            'Revert Terraform variable pool_size to 40 and re-apply; reload Nginx config from previous revision.',
        },
      },
    },
    {
      op: 'PUT',
      table: 'tickets',
      id: ids.chg2,
      data: {
        ticket_type: 'change_request',
        title: 'Rotate TLS certificates for internal staging ingress',
        description: 'Routine 90-day certificate rotation for staging wildcard ingress endpoints.',
        status: 'draft',
        priority: 'low',
        requester_email: 'secops@demo.kinet.invalid',
        requester_name: 'Security Operations',
        assignee_id: operatorUser.id,
        details: {
          change_type: 'standard',
          risk_level: 'low',
          planned_start_at: '2026-12-18T05:00:00Z',
          planned_end_at: '2026-12-18T05:30:00Z',
          rollback_plan: 'Restore previous Kubernetes TLS secret from encrypted backup.',
        },
      },
    },

    // Problems (2)
    {
      op: 'PUT',
      table: 'tickets',
      id: ids.prb1,
      data: {
        ticket_type: 'problem',
        title: 'Connection pool exhaustion under bursty checkout traffic',
        description:
          'Recurring upstream 502 spikes traced to long-running reporting queries sharing the primary OLTP connection pool.',
        status: 'root_cause_identified',
        priority: 'high',
        requester_email: 'platform-sre@demo.kinet.invalid',
        requester_name: 'Platform SRE',
        assignee_id: operatorUser.id,
        details: {
          affected_service: 'checkout-api',
          root_cause:
            'Ad-hoc analytics queries held idle-in-transaction connections against the primary writer pool.',
          workaround:
            'Temporarily shed non-critical reporting jobs during peak hours and recycle idle connections after 30s.',
        },
      },
    },
    {
      op: 'PUT',
      table: 'tickets',
      id: ids.prb2,
      data: {
        ticket_type: 'problem',
        title: 'Webhook retry worker lacks per-tenant rate isolation',
        description:
          'A single slow downstream tenant can saturate all worker slots and delay unrelated webhook deliveries.',
        status: 'investigating',
        priority: 'medium',
        requester_email: 'billing-ops@demo.kinet.invalid',
        requester_name: 'Billing Operations',
        assignee_id: operatorUser.id,
        details: {
          affected_service: 'webhook-dispatcher',
          workaround: 'Manually pause failing tenant queues when backlog exceeds 500 messages.',
        },
      },
    },

    // Releases (2)
    {
      op: 'PUT',
      table: 'tickets',
      id: ids.rel1,
      data: {
        ticket_type: 'release',
        title: 'Core Platform v2.14.0 production rollout',
        description:
          'Includes checkout connection pool tuning, webhook circuit breaker, and updated PostgreSQL driver.',
        status: 'ready',
        priority: 'high',
        requester_email: 'release-eng@demo.kinet.invalid',
        requester_name: 'Release Engineering',
        assignee_id: operatorUser.id,
        details: {
          version_tag: 'v2.14.0',
          environment: 'production',
          planned_release_at: '2026-12-15T02:00:00Z',
          release_notes:
            'Includes CHG pool isolation fix, per-tenant webhook circuit breaker, and updated dependency patches.',
        },
      },
    },
    {
      op: 'PUT',
      table: 'tickets',
      id: ids.rel2,
      data: {
        ticket_type: 'release',
        title: 'Requester Portal v2.13.4 patch release',
        description: 'Accessibility contrast improvements and faster ticket detail pagination.',
        status: 'deployed',
        priority: 'low',
        requester_email: 'release-eng@demo.kinet.invalid',
        requester_name: 'Release Engineering',
        assignee_id: operatorUser.id,
        details: {
          version_tag: 'v2.13.4',
          environment: 'production',
          planned_release_at: '2026-12-07T02:00:00Z',
          released_at: '2026-12-07T02:18:00Z',
          release_notes: 'Deployed cleanly with zero error-rate regression.',
        },
      },
    },

    // Requests (2) — owned by Demo Requester so /portal immediately shows items
    {
      op: 'PUT',
      table: 'tickets',
      id: ids.req1,
      data: {
        ticket_type: 'request',
        title: 'Grant read-only AWS staging access for QA verification',
        description:
          'Please add my account to the staging-readonly IAM group so I can verify release v2.14.0 logs.',
        status: 'in_progress',
        priority: 'medium',
        requester_id: requesterUser.id,
        requester_email: requesterUser.email,
        requester_name: requesterUser.display_name,
        assignee_id: operatorUser.id,
        details: {
          request_category: 'access',
          target_system: 'aws',
          requested_due_at: '2026-12-16T09:00:00Z',
        },
      },
    },
    {
      op: 'PUT',
      table: 'tickets',
      id: ids.req2,
      data: {
        ticket_type: 'request',
        title: 'Provision GitHub repository write access for onboarding',
        description:
          'New team member starting Monday needs write permissions on the internal runbooks repository.',
        status: 'new',
        priority: 'low',
        requester_id: requesterUser.id,
        requester_email: requesterUser.email,
        requester_name: requesterUser.display_name,
        details: {
          request_category: 'account',
          target_system: 'github',
          requested_due_at: '2026-12-20T09:00:00Z',
        },
      },
    },

    // Inquiry (1) — owned by Demo Requester
    {
      op: 'PUT',
      table: 'tickets',
      id: ids.inq1,
      data: {
        ticket_type: 'inquiry',
        title: 'How do I configure VPN split-tunneling on macOS?',
        description:
          'I need to reach internal staging dashboards while keeping video calls routed directly over my home ISP.',
        status: 'waiting_on_requester',
        priority: 'low',
        requester_id: requesterUser.id,
        requester_email: requesterUser.email,
        requester_name: requesterUser.display_name,
        assignee_id: operatorUser.id,
        details: {
          category: 'vpn',
          channel: 'portal',
        },
      },
    },
  ];

  const ticketResult = await uploadOps(opToken, ticketOps);
  console.log(`[seed-demo] Created ${Object.keys(ticketResult.ticket_keys ?? {}).length} demo tickets`);

  // 4. Add comments (public + internal) and ticket links
  const followUpOps = [
    {
      op: 'PUT',
      table: 'ticket_comments',
      id: uuidv7(),
      data: {
        ticket_id: ids.inc1,
        visibility: 'internal',
        body: 'PgBouncer wait queue peaked at 112 clients. Coordinating emergency pool increase in the linked Change Request.',
      },
    },
    {
      op: 'PUT',
      table: 'ticket_comments',
      id: uuidv7(),
      data: {
        ticket_id: ids.inc1,
        visibility: 'public',
        body: 'We have identified the bottleneck in the checkout connection pool and scheduled an emergency mitigation.',
      },
    },
    {
      op: 'PUT',
      table: 'ticket_comments',
      id: uuidv7(),
      data: {
        ticket_id: ids.req1,
        visibility: 'public',
        body: 'Manager approval verified. Provisioning the staging-readonly role now and will confirm once active.',
      },
    },
    {
      op: 'PUT',
      table: 'ticket_comments',
      id: uuidv7(),
      data: {
        ticket_id: ids.req1,
        visibility: 'internal',
        body: 'Internal note: verify MFA enrollment in IAM Identity Center before activating group membership.',
      },
    },
    {
      op: 'PUT',
      table: 'ticket_comments',
      id: uuidv7(),
      data: {
        ticket_id: ids.inq1,
        visibility: 'public',
        body: 'Please select the "Corp-Split" profile in the VPN client preferences and let us know if staging dashboards load.',
      },
    },
    {
      op: 'PUT',
      table: 'ticket_links',
      id: uuidv7(),
      data: {
        source_ticket_id: ids.inc1,
        target_ticket_id: ids.prb1,
        link_type: 'caused_by',
      },
    },
    {
      op: 'PUT',
      table: 'ticket_links',
      id: uuidv7(),
      data: {
        source_ticket_id: ids.inc1,
        target_ticket_id: ids.chg1,
        link_type: 'resolved_by',
      },
    },
    {
      op: 'PUT',
      table: 'ticket_links',
      id: uuidv7(),
      data: {
        source_ticket_id: ids.chg1,
        target_ticket_id: ids.rel1,
        link_type: 'included_in',
      },
    },
    {
      op: 'PUT',
      table: 'ticket_links',
      id: uuidv7(),
      data: {
        source_ticket_id: ids.inc2,
        target_ticket_id: ids.prb2,
        link_type: 'related_to',
      },
    },
  ];

  await uploadOps(opToken, followUpOps);
  console.log('[seed-demo] Added demo comments and ticket links. Seeding complete.');
}

run().catch((err) => {
  console.error('[seed-demo] FAILED:', err);
  process.exit(1);
});
