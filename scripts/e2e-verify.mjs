#!/usr/bin/env node
import assert from 'node:assert/strict';
import { createHash, randomBytes } from 'node:crypto';

const WEB_URL = (process.env.KINET_WEB_URL ?? 'http://localhost:3000').replace(/\/+$/, '');
const API_URL = (process.env.KINET_API_URL ?? 'http://localhost:8080').replace(/\/+$/, '');
const ADMIN_EMAIL = process.env.KINET_ADMIN_EMAIL ?? 'admin@kinet.local';
const ADMIN_PASSWORD = process.env.KINET_ADMIN_PASSWORD ?? 'kinet-e2e-admin-pw';
const OPERATOR_EMAIL = process.env.KINET_OPERATOR_EMAIL;
const OPERATOR_PASSWORD = process.env.KINET_OPERATOR_PASSWORD;

let monotonicCounter = 0;
let lastTimestampMs = 0;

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
  // 48-bit big-endian Unix ms timestamp
  const tsHi = Math.floor(now / 0x10000);
  const tsLo = now & 0xffff;
  bytes.writeUInt32BE(tsHi >>> 0, 0);
  bytes.writeUInt16BE(tsLo, 4);
  // Version 7 (0111) + 12-bit monotonic sequence
  bytes[6] = 0x70 | ((monotonicCounter >>> 8) & 0x0f);
  bytes[7] = monotonicCounter & 0xff;
  // RFC 9562 variant (10xx)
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

function decodeJwt(token) {
  const parts = token.split('.');
  assert.equal(parts.length, 3, 'JWT must contain header.payload.signature');
  const header = JSON.parse(Buffer.from(parts[0], 'base64url').toString('utf8'));
  const payload = JSON.parse(Buffer.from(parts[1], 'base64url').toString('utf8'));
  return { header, payload };
}

function extractRefreshCookie(headers) {
  const setCookie = headers.get('set-cookie') ?? '';
  const match = setCookie.match(/kinet_refresh=([^;]+)/);
  return match ? match[1] : null;
}

function hasOperatorBucket(checkpoint) {
  return (
    Array.isArray(checkpoint?.buckets) &&
    checkpoint.buckets.some(
      (bucket) => typeof bucket.bucket === 'string' && bucket.bucket.includes('operator_active'),
    )
  );
}

async function requestJson(url, options = {}) {
  const headers = new Headers(options.headers ?? {});
  if (options.token) {
    headers.set('Authorization', `Bearer ${options.token}`);
  }
  let body = options.body;
  if (
    body !== undefined &&
    typeof body !== 'string' &&
    !(body instanceof FormData) &&
    !(body instanceof Uint8Array)
  ) {
    body = JSON.stringify(body);
    if (!headers.has('Content-Type')) {
      headers.set('Content-Type', 'application/json');
    }
  }

  const res = await fetch(url, {
    method: options.method ?? 'GET',
    headers,
    body,
    signal: options.signal ?? AbortSignal.timeout(15_000),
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
  // kinet-api JSON bodies under /api/ are `{ meta, data, error }` envelopes: verify the shape and
  // expose `data` on success or the `{ code, message, details? }` error object otherwise.
  if (json !== null && new URL(url).pathname.startsWith('/api/')) {
    assert.ok(
      typeof json.meta?.request_id === 'string' && 'data' in json && 'error' in json,
      `${url} must return a { meta, data, error } envelope, got ${text.slice(0, 200)}`,
    );
    if (res.ok) {
      assert.equal(json.error, null, `${url} succeeded with a non-null error`);
      json = json.data;
    } else {
      assert.equal(json.data, null, `${url} failed with non-null data`);
      json = json.error;
    }
  }
  return { status: res.status, headers: res.headers, text, json };
}

async function readPowerSyncLines(url, token, { maxLines = 200, timeoutMs = 10_000 } = {}) {
  const controller = new AbortController();
  const timer = setTimeout(() => controller.abort(new Error('PowerSync stream read timeout')), timeoutMs);

  const headers = {
    'Content-Type': 'application/json',
    Accept: 'application/x-ndjson',
  };
  if (token) {
    headers.Authorization = `Bearer ${token}`;
  }

  try {
    const res = await fetch(url, {
      method: 'POST',
      headers,
      body: JSON.stringify({
        buckets: [],
        include_checksum: true,
        client_id: uuidv7(),
        parameters: {},
        streams: { include_defaults: true, subscriptions: [] },
      }),
      signal: controller.signal,
    });

    if (!res.ok) {
      const text = await res.text();
      return { status: res.status, headers: res.headers, lines: [], rawError: text };
    }

    assert.ok(res.body, 'PowerSync stream response must have a readable body');
    const reader = res.body.getReader();
    const decoder = new TextDecoder();
    let buffer = '';
    const lines = [];

    while (lines.length < maxLines) {
      const { value, done } = await reader.read();
      if (done) {
        break;
      }
      buffer += decoder.decode(value, { stream: true });
      let newlineIdx = buffer.indexOf('\n');
      while (newlineIdx !== -1) {
        const rawLine = buffer.slice(0, newlineIdx).trim();
        buffer = buffer.slice(newlineIdx + 1);
        if (rawLine.length > 0) {
          lines.push(JSON.parse(rawLine));
          if (lines.length >= maxLines) {
            break;
          }
        }
        newlineIdx = buffer.indexOf('\n');
      }
      if (lines.some((line) => 'checkpoint_complete' in line)) {
        break;
      }
    }

    await reader.cancel().catch(() => {});
    return { status: res.status, headers: res.headers, lines, rawError: null };
  } finally {
    clearTimeout(timer);
    controller.abort();
  }
}

const STATIC_IMPORT_RE =
  /(?:^|[;}\n\r])\s*(?:import(?:\s*\{[^}]*\}\s*from\s*|\s*\*\s*as\s+[\w$]+\s*from\s*|\s+[\w$]+(?:\s*,\s*(?:\{[^}]*\}|\*\s*as\s+[\w$]+))?\s*from\s*|\s*)|export(?:\s*\{[^}]*\}\s*from\s*|\s*\*(?:\s*as\s+[\w$]+)?\s*from\s*))["'](\.[^"']+)["']/g;

function extractStaticRelativeImports(code) {
  const imports = [];
  STATIC_IMPORT_RE.lastIndex = 0;
  let match;
  while ((match = STATIC_IMPORT_RE.exec(code)) !== null) {
    imports.push(match[1]);
  }
  return imports;
}

function stripViteMapDeps(code) {
  return code.replace(/const\s+__vite__mapDeps\s*=[^;]+;/g, '');
}

async function fetchReachableJsGraph(entryAssetPaths) {
  const visited = new Map();
  const queue = [...entryAssetPaths];

  while (queue.length > 0) {
    const assetPath = queue.shift();
    if (visited.has(assetPath)) {
      continue;
    }

    const res = await fetch(`${WEB_URL}${assetPath}`, {
      signal: AbortSignal.timeout(10_000),
    });
    assert.equal(res.status, 200, `Expected 200 fetching asset ${assetPath}, got ${res.status}`);
    const contentType = res.headers.get('content-type') ?? '';
    assert.match(
      contentType,
      /javascript|ecmascript/,
      `Expected JS content-type for ${assetPath}, got ${contentType}`,
    );

    const code = await res.text();
    visited.set(assetPath, code);

    for (const rel of extractStaticRelativeImports(code)) {
      const resolvedUrl = new URL(rel, `${WEB_URL}${assetPath}`);
      if (!visited.has(resolvedUrl.pathname)) {
        queue.push(resolvedUrl.pathname);
      }
    }
  }

  return visited;
}

async function run() {
  const runId = `${Date.now()}-${randomBytes(3).toString('hex')}`;
  console.log(`Starting kinet full-stack E2E verification (runId=${runId}) against ${WEB_URL}`);

  // ---------------------------------------------------------------------------
  // 1. Health, Readiness & JWKS
  // ---------------------------------------------------------------------------
  const healthProxy = await requestJson(`${WEB_URL}/healthz`);
  assert.equal(healthProxy.status, 200, 'GET /healthz via Nginx must return 200');
  assert.equal(healthProxy.json?.status, 'ok');

  const readyProxy = await requestJson(`${WEB_URL}/readyz`);
  assert.equal(readyProxy.status, 200, 'GET /readyz via Nginx must return 200');
  assert.equal(readyProxy.json?.status, 'ready');

  const healthDirect = await requestJson(`${API_URL}/healthz`);
  assert.equal(healthDirect.status, 200, 'Direct API GET /healthz must return 200');
  assert.equal(healthDirect.json?.status, 'ok');

  const jwksRes = await requestJson(`${WEB_URL}/.well-known/jwks.json`);
  assert.equal(jwksRes.status, 200, 'GET /.well-known/jwks.json must return 200');
  assert.ok(Array.isArray(jwksRes.json?.keys) && jwksRes.json.keys.length >= 1, 'JWKS must contain at least one key');
  const primaryJwk = jwksRes.json.keys[0];
  assert.equal(primaryJwk.kty, 'RSA');
  assert.equal(primaryJwk.alg, 'RS256');
  assert.equal(primaryJwk.use, 'sig');
  assert.ok(typeof primaryJwk.kid === 'string' && primaryJwk.kid.length > 0);
  assert.ok(typeof primaryJwk.n === 'string' && primaryJwk.n.length > 100);
  assert.ok(typeof primaryJwk.e === 'string' && primaryJwk.e.length > 0);
  console.log('[PASS 1/10] Health, readiness, and RSA JWKS verified');

  // ---------------------------------------------------------------------------
  // 2. Admin (& Optional Seeded Operator) Login + Live PowerSync Streaming
  // ---------------------------------------------------------------------------
  if ((OPERATOR_EMAIL && !OPERATOR_PASSWORD) || (!OPERATOR_EMAIL && OPERATOR_PASSWORD)) {
    assert.fail('KINET_OPERATOR_EMAIL and KINET_OPERATOR_PASSWORD must both be set when providing a pre-seeded operator');
  }

  const adminLogin = await requestJson(`${WEB_URL}/api/v1/auth/login`, {
    method: 'POST',
    body: { tenant: 'default', email: ADMIN_EMAIL, password: ADMIN_PASSWORD },
  });
  assert.equal(adminLogin.status, 200, `Admin login failed: ${adminLogin.text}`);
  const adminToken = adminLogin.json?.access_token;
  assert.ok(typeof adminToken === 'string' && adminToken.length > 0);
  assert.equal(adminLogin.json?.user?.role, 'admin');
  assert.equal(
    adminLogin.json?.attachments?.enabled,
    true,
    'Login session must report attachments enabled with the bundled object storage',
  );
  const attachmentPartBytes = adminLogin.json?.attachments?.part_bytes;
  assert.equal(
    attachmentPartBytes,
    5 * 1024 * 1024,
    'Login session must advertise 5 MiB multipart chunk size',
  );
  assert.equal(
    adminLogin.json?.attachments?.single_upload_max_bytes,
    attachmentPartBytes,
    'Login session must cap single-POST uploads at part_bytes',
  );
  assert.ok(
    adminLogin.json?.attachments?.max_bytes > attachmentPartBytes,
    'Login session max_bytes must exceed single-POST threshold for multipart uploads',
  );
  assert.ok(extractRefreshCookie(adminLogin.headers), 'Login must set HttpOnly kinet_refresh cookie');

  const decodedAdmin = decodeJwt(adminToken);
  assert.equal(decodedAdmin.header.alg, 'RS256');
  assert.ok(
    jwksRes.json.keys.some((k) => k.kid === decodedAdmin.header.kid),
    'Admin JWT kid must match published JWKS',
  );
  assert.equal(decodedAdmin.payload.kinet_role, 'admin');
  assert.ok(decodedAdmin.payload.aud.includes('kinet-api'));
  assert.ok(decodedAdmin.payload.aud.includes('kinet-powersync'));

  const unauthStream = await readPowerSyncLines(`${WEB_URL}/powersync/sync/stream`, null, {
    maxLines: 1,
    timeoutMs: 5_000,
  });
  assert.equal(unauthStream.status, 401, 'Unauthenticated PowerSync /sync/stream must return 401');

  const adminStream = await readPowerSyncLines(`${WEB_URL}/powersync/sync/stream`, adminToken, {
    maxLines: 5,
    timeoutMs: 8_000,
  });
  assert.equal(adminStream.status, 200, `Admin PowerSync stream failed: ${adminStream.rawError}`);
  assert.ok(adminStream.lines.length >= 1, 'Expected immediate NDJSON checkpoint line through Nginx proxy');
  const adminCheckpoint = adminStream.lines.find((line) => 'checkpoint' in line)?.checkpoint;
  assert.ok(adminCheckpoint, 'PowerSync stream must deliver a checkpoint frame');
  assert.ok(
    hasOperatorBucket(adminCheckpoint),
    `Admin checkpoint must include operator_active bucket; got ${JSON.stringify(adminCheckpoint)}`,
  );

  let seededOperatorToken = null;
  if (OPERATOR_EMAIL && OPERATOR_PASSWORD) {
    const opLogin = await requestJson(`${WEB_URL}/api/v1/auth/login`, {
      method: 'POST',
      body: { tenant: 'default', email: OPERATOR_EMAIL, password: OPERATOR_PASSWORD },
    });
    assert.equal(opLogin.status, 200, `Seeded operator login failed: ${opLogin.text}`);
    seededOperatorToken = opLogin.json?.access_token;
    assert.ok(typeof seededOperatorToken === 'string' && seededOperatorToken.length > 0);
    assert.equal(opLogin.json?.user?.role, 'operator');
    assert.ok(extractRefreshCookie(opLogin.headers), 'Operator login must set HttpOnly kinet_refresh cookie');

    const decodedSeededOp = decodeJwt(seededOperatorToken);
    assert.equal(decodedSeededOp.payload.kinet_role, 'operator');

    const opStream = await readPowerSyncLines(`${WEB_URL}/powersync/sync/stream`, seededOperatorToken, {
      maxLines: 5,
      timeoutMs: 8_000,
    });
    assert.equal(opStream.status, 200, `Seeded operator PowerSync stream failed: ${opStream.rawError}`);
    const opCheckpoint = opStream.lines.find((line) => 'checkpoint' in line)?.checkpoint;
    assert.ok(
      hasOperatorBucket(opCheckpoint),
      `Operator checkpoint must include operator_active bucket; got ${JSON.stringify(opCheckpoint)}`,
    );
  }
  console.log('[PASS 2/10] Admin RS256 login & live PowerSync streaming via Nginx verified');

  // ---------------------------------------------------------------------------
  // 3. Admin User Management API (/api/v1/users), RBAC & Password Reset Revocation
  // ---------------------------------------------------------------------------
  const e2eOpEmail = `e2e-operator-${runId}@example.com`;
  const e2eOpInitialPassword = 'operator-e2e-password-123';
  const e2eOpResetPassword = 'operator-e2e-password-456';

  const createOpRes = await requestJson(`${WEB_URL}/api/v1/users`, {
    method: 'POST',
    token: adminToken,
    body: {
      email: e2eOpEmail,
      display_name: 'E2E Operator',
      password: e2eOpInitialPassword,
      role: 'operator',
    },
  });
  assert.equal(createOpRes.status, 201, `Creating operator via /api/v1/users failed: ${createOpRes.text}`);
  const e2eOpId = createOpRes.json?.id;
  assert.ok(typeof e2eOpId === 'string' && e2eOpId.length > 0);
  assert.equal(createOpRes.json?.role, 'operator');
  assert.equal(createOpRes.json?.is_active, true);

  const e2eOpLogin = await requestJson(`${WEB_URL}/api/v1/auth/login`, {
    method: 'POST',
    body: { tenant: 'default', email: e2eOpEmail, password: e2eOpInitialPassword },
  });
  assert.equal(e2eOpLogin.status, 200, `Created operator login failed: ${e2eOpLogin.text}`);
  assert.equal(e2eOpLogin.json?.user?.role, 'operator');
  const e2eOpTokenInitial = e2eOpLogin.json?.access_token;
  assert.ok(typeof e2eOpTokenInitial === 'string' && e2eOpTokenInitial.length > 0);
  const e2eOpRefreshCookie = extractRefreshCookie(e2eOpLogin.headers);
  assert.ok(e2eOpRefreshCookie, 'Operator login must set HttpOnly kinet_refresh cookie');

  const e2eOpStream = await readPowerSyncLines(`${WEB_URL}/powersync/sync/stream`, e2eOpTokenInitial, {
    maxLines: 5,
    timeoutMs: 8_000,
  });
  assert.equal(e2eOpStream.status, 200, `Created operator PowerSync stream failed: ${e2eOpStream.rawError}`);
  const e2eOpCheckpoint = e2eOpStream.lines.find((line) => 'checkpoint' in line)?.checkpoint;
  assert.ok(
    hasOperatorBucket(e2eOpCheckpoint),
    `Operator checkpoint must include operator_active bucket; got ${JSON.stringify(e2eOpCheckpoint)}`,
  );

  // Operators must receive 403 Forbidden on admin user management endpoints
  const opForbiddenList = await requestJson(`${WEB_URL}/api/v1/users`, {
    token: e2eOpTokenInitial,
  });
  assert.equal(opForbiddenList.status, 403, 'Operator must receive 403 on GET /api/v1/users');

  const opForbiddenCreate = await requestJson(`${WEB_URL}/api/v1/users`, {
    method: 'POST',
    token: e2eOpTokenInitial,
    body: {
      email: `e2e-forbidden-${runId}@example.com`,
      display_name: 'Forbidden User',
      password: 'password-12345',
      role: 'requester',
    },
  });
  assert.equal(opForbiddenCreate.status, 403, 'Operator must receive 403 on POST /api/v1/users');

  // Admin can list, update, and reset password (revoking active refresh tokens)
  const listUsersRes = await requestJson(
    `${WEB_URL}/api/v1/users?q=email:eq:${encodeURIComponent(e2eOpEmail)}`,
    { token: adminToken },
  );
  assert.equal(listUsersRes.status, 200, `GET /api/v1/users failed: ${listUsersRes.text}`);
  assert.ok(
    listUsersRes.json?.items?.some((u) => u.id === e2eOpId && u.email === e2eOpEmail),
    'GET /api/v1/users must return the newly created operator',
  );

  const patchUserRes = await requestJson(`${WEB_URL}/api/v1/users/${e2eOpId}`, {
    method: 'PATCH',
    token: adminToken,
    body: { display_name: 'E2E Operator Updated' },
  });
  assert.equal(patchUserRes.status, 200, `PATCH /api/v1/users/{id} failed: ${patchUserRes.text}`);
  assert.equal(patchUserRes.json?.display_name, 'E2E Operator Updated');
  assert.equal(patchUserRes.json?.role, 'operator');

  const preResetRefreshRes = await requestJson(`${WEB_URL}/api/v1/auth/refresh`, {
    method: 'POST',
    headers: { Cookie: `kinet_refresh=${e2eOpRefreshCookie}` },
  });
  assert.equal(
    preResetRefreshRes.status,
    200,
    `Pre-reset refresh must return 200 OK, got ${preResetRefreshRes.status}: ${preResetRefreshRes.text}`,
  );
  const rotatedOpRefreshCookie = extractRefreshCookie(preResetRefreshRes.headers);
  assert.ok(rotatedOpRefreshCookie, 'Refresh must rotate HttpOnly kinet_refresh cookie');

  const resetPwRes = await requestJson(`${WEB_URL}/api/v1/users/${e2eOpId}/reset-password`, {
    method: 'POST',
    token: adminToken,
    body: { password: e2eOpResetPassword },
  });
  assert.equal(resetPwRes.status, 204, `POST /api/v1/users/{id}/reset-password failed: ${resetPwRes.text}`);

  const revokedRefreshRes = await requestJson(`${WEB_URL}/api/v1/auth/refresh`, {
    method: 'POST',
    headers: { Cookie: `kinet_refresh=${rotatedOpRefreshCookie}` },
  });
  assert.equal(
    revokedRefreshRes.status,
    401,
    `Rotated refresh token must be revoked after password reset, got ${revokedRefreshRes.status}`,
  );

  const oldPwLogin = await requestJson(`${WEB_URL}/api/v1/auth/login`, {
    method: 'POST',
    body: { tenant: 'default', email: e2eOpEmail, password: e2eOpInitialPassword },
  });
  assert.equal(oldPwLogin.status, 401, 'Old password must fail after reset-password');

  const newPwLogin = await requestJson(`${WEB_URL}/api/v1/auth/login`, {
    method: 'POST',
    body: { tenant: 'default', email: e2eOpEmail, password: e2eOpResetPassword },
  });
  assert.equal(newPwLogin.status, 200, `Login with reset password failed: ${newPwLogin.text}`);
  const operatorToken = seededOperatorToken ?? newPwLogin.json?.access_token;
  assert.ok(typeof operatorToken === 'string' && operatorToken.length > 0);
  console.log('[PASS 3/10] Admin user management (/api/v1/users), RBAC & password reset revocation verified');

  // ---------------------------------------------------------------------------
  // 4. Concurrent Edit Check (Disjoint Auto-Merge + Same-Field 409 Conflict)
  // ---------------------------------------------------------------------------
  const incidentId = uuidv7();
  const createInc = await requestJson(`${WEB_URL}/api/v1/sync/upload`, {
    method: 'POST',
    token: operatorToken,
    body: {
      request_id: uuidv7(),
      ops: [
        {
          op: 'PUT',
          table: 'tickets',
          id: incidentId,
          data: {
            ticket_type: 'incident',
            title: `E2E Checkout 502 Outage ${runId}`,
            description: 'Gateway returning 502 on payment callback',
            status: 'new',
            priority: 'medium',
            requester_email: 'oncall@example.com',
            details: {
              severity: 'sev2',
              affected_service: 'checkout',
            },
          },
        },
      ],
    },
  });
  assert.equal(createInc.status, 200, `Incident creation failed: ${createInc.text}`);
  assert.equal(createInc.json?.ok, true);
  const incKey = createInc.json?.ticket_keys?.[incidentId];
  assert.ok(typeof incKey === 'string' && incKey.startsWith('INC-'), `Expected INC-* key, got ${incKey}`);

  // Server edit #1 (v1 -> v2): priority medium -> high
  const patchPriority = await requestJson(`${WEB_URL}/api/v1/sync/upload`, {
    method: 'POST',
    token: operatorToken,
    body: {
      request_id: uuidv7(),
      ops: [
        {
          op: 'PATCH',
          table: 'tickets',
          id: incidentId,
          expected_version: 1,
          previous: { version: 1, priority: 'medium' },
          data: { priority: 'high' },
        },
      ],
    },
  });
  assert.equal(patchPriority.status, 200, `Priority PATCH failed: ${patchPriority.text}`);

  // Disjoint stale client edit (expected_version 1 -> v3): details.severity sev2 -> sev1
  const patchDisjointDetails = await requestJson(`${WEB_URL}/api/v1/sync/upload`, {
    method: 'POST',
    token: operatorToken,
    body: {
      request_id: uuidv7(),
      ops: [
        {
          op: 'PATCH',
          table: 'tickets',
          id: incidentId,
          expected_version: 1,
          previous: {
            version: 1,
            details: JSON.stringify({ severity: 'sev2', affected_service: 'checkout' }),
          },
          data: {
            details: {
              severity: 'sev1',
              affected_service: 'checkout',
            },
          },
        },
      ],
    },
  });
  assert.equal(
    patchDisjointDetails.status,
    200,
    `Disjoint PATCH must auto-merge cleanly, got ${patchDisjointDetails.status}: ${patchDisjointDetails.text}`,
  );

  const mergedDetail = await requestJson(`${WEB_URL}/api/v1/tickets/${incidentId}`, {
    token: operatorToken,
  });
  assert.equal(mergedDetail.status, 200);
  assert.equal(mergedDetail.json?.ticket?.version, 3);
  assert.equal(mergedDetail.json?.ticket?.priority, 'high');
  assert.equal(mergedDetail.json?.ticket?.details?.severity, 'sev1');
  assert.equal(mergedDetail.json?.ticket?.details?.affected_service, 'checkout');

  // Same-field stale collision (expected_version 1, priority medium -> urgent vs server high)
  const patchConflict = await requestJson(`${WEB_URL}/api/v1/sync/upload`, {
    method: 'POST',
    token: operatorToken,
    body: {
      request_id: uuidv7(),
      ops: [
        {
          op: 'PATCH',
          table: 'tickets',
          id: incidentId,
          expected_version: 1,
          previous: { version: 1, priority: 'medium' },
          data: { priority: 'urgent' },
        },
      ],
    },
  });
  assert.equal(patchConflict.status, 409, `Same-field collision must return 409, got ${patchConflict.status}`);
  assert.equal(patchConflict.json?.code, 'conflict');
  assert.ok(Array.isArray(patchConflict.json?.details?.conflicts));
  const priorityConflict = patchConflict.json.details.conflicts.find((c) => c.field === 'priority');
  assert.ok(priorityConflict, '409 payload must report priority field conflict');
  assert.equal(priorityConflict.server_value, 'high');
  assert.equal(priorityConflict.client_value, 'urgent');
  console.log(`[PASS 4/10] Concurrent edits verified on ${incKey} (disjoint merge + 409 conflict)`);

  // ---------------------------------------------------------------------------
  // 5. Shadow-Requester Auto-Linking
  // ---------------------------------------------------------------------------
  const inquiryId = uuidv7();
  const aliceCanonicalEmail = `e2e-alice-${runId}@example.com`;
  const aliceMessyEmail = ` E2E-Alice-${runId}@Example.COM `;
  const alicePassword = 'alice-e2e-password-123';

  const createInq = await requestJson(`${WEB_URL}/api/v1/sync/upload`, {
    method: 'POST',
    token: operatorToken,
    body: {
      request_id: uuidv7(),
      ops: [
        {
          op: 'PUT',
          table: 'tickets',
          id: inquiryId,
          data: {
            ticket_type: 'inquiry',
            title: `E2E Shadow Inquiry ${runId}`,
            description: 'Need billing statement export',
            status: 'new',
            priority: 'medium',
            requester_id: null,
            requester_email: aliceMessyEmail,
            requester_name: 'Alice E2E',
            details: {
              category: 'billing',
              channel: 'email',
            },
          },
        },
      ],
    },
  });
  assert.equal(createInq.status, 200, `Inquiry creation failed: ${createInq.text}`);
  const inqKey = createInq.json?.ticket_keys?.[inquiryId];
  assert.ok(typeof inqKey === 'string' && inqKey.startsWith('INQ-'), `Expected INQ-* key, got ${inqKey}`);

  const preLinkDetail = await requestJson(`${WEB_URL}/api/v1/tickets/${inquiryId}`, {
    token: operatorToken,
  });
  assert.equal(preLinkDetail.status, 200);
  assert.equal(preLinkDetail.json?.ticket?.requester_id, null);
  assert.equal(preLinkDetail.json?.ticket?.requester_email, aliceCanonicalEmail);

  const createAlice = await requestJson(`${WEB_URL}/api/v1/users`, {
    method: 'POST',
    token: adminToken,
    body: {
      email: aliceCanonicalEmail,
      display_name: 'Alice E2E',
      password: alicePassword,
      role: 'requester',
    },
  });
  assert.equal(createAlice.status, 201, `Creating requester user failed: ${createAlice.text}`);
  assert.equal(createAlice.json?.role, 'requester');
  const aliceId = createAlice.json?.id;
  assert.ok(typeof aliceId === 'string' && aliceId.length > 0);

  const aliceLogin = await requestJson(`${WEB_URL}/api/v1/auth/login`, {
    method: 'POST',
    body: { tenant: 'default', email: aliceCanonicalEmail, password: alicePassword },
  });
  assert.equal(aliceLogin.status, 200, `Alice login failed: ${aliceLogin.text}`);
  assert.equal(aliceLogin.json?.user?.role, 'requester');
  const aliceToken = aliceLogin.json?.access_token;
  assert.ok(typeof aliceToken === 'string' && aliceToken.length > 0);

  const reqForbiddenUsers = await requestJson(`${WEB_URL}/api/v1/users`, {
    token: aliceToken,
  });
  assert.equal(reqForbiddenUsers.status, 403, 'Requester must receive 403 on GET /api/v1/users');

  const aliceList = await requestJson(`${WEB_URL}/api/v1/portal/tickets`, {
    token: aliceToken,
  });
  assert.equal(aliceList.status, 200, `Portal ticket list failed: ${aliceList.text}`);
  const linkedTicket = aliceList.json?.items?.find((t) => t.id === inquiryId);
  assert.ok(linkedTicket, 'Alice must see her shadow-linked Inquiry in /api/v1/portal/tickets');
  assert.equal(linkedTicket.ticket_key, inqKey);
  assert.equal(linkedTicket.requester_id, aliceId);

  // Verify PowerSync audience isolation: requester JWT must omit kinet-powersync and be rejected
  const decodedAlice = decodeJwt(aliceToken);
  assert.equal(decodedAlice.payload.kinet_role, 'requester');
  assert.ok(decodedAlice.payload.aud.includes('kinet-api'));
  assert.equal(
    decodedAlice.payload.aud.includes('kinet-powersync'),
    false,
    `Requester JWT must omit kinet-powersync audience; got ${JSON.stringify(decodedAlice.payload.aud)}`,
  );

  const aliceStream = await readPowerSyncLines(`${WEB_URL}/powersync/sync/stream`, aliceToken, {
    maxLines: 3,
    timeoutMs: 6_000,
  });
  assert.ok(
    aliceStream.status === 401 || aliceStream.status === 403,
    `Requester PowerSync stream must be rejected with 401/403, got ${aliceStream.status}`,
  );
  assert.equal(
    aliceStream.lines.length,
    0,
    'Rejected requester PowerSync stream must not deliver any lines',
  );
  console.log(`[PASS 5/10] Shadow-requester auto-linking & sync isolation verified on ${inqKey}`);

  // ---------------------------------------------------------------------------
  // 6. Requester Isolation (Public-only comments + 403 on operator endpoints)
  // ---------------------------------------------------------------------------
  const pubCommentId = uuidv7();
  const intCommentId = uuidv7();
  const secretInternalBody = `INTERNAL_ONLY_SECRET_${runId}`;
  const publicBody = `Public update for Alice ${runId}`;

  const postComments = await requestJson(`${WEB_URL}/api/v1/sync/upload`, {
    method: 'POST',
    token: operatorToken,
    body: {
      request_id: uuidv7(),
      ops: [
        {
          op: 'PUT',
          table: 'ticket_comments',
          id: pubCommentId,
          data: {
            ticket_id: inquiryId,
            visibility: 'public',
            body: publicBody,
          },
        },
        {
          op: 'PUT',
          table: 'ticket_comments',
          id: intCommentId,
          data: {
            ticket_id: inquiryId,
            visibility: 'internal',
            body: secretInternalBody,
          },
        },
      ],
    },
  });
  assert.equal(postComments.status, 200, `Adding comments failed: ${postComments.text}`);

  const alicePortalDetail = await requestJson(`${WEB_URL}/api/v1/portal/tickets/${inquiryId}`, {
    token: aliceToken,
  });
  assert.equal(alicePortalDetail.status, 200, `Portal detail failed: ${alicePortalDetail.text}`);
  assert.deepEqual(Object.keys(alicePortalDetail.json), ['ticket']);
  const aliceComments = await requestJson(
    `${WEB_URL}/api/v1/portal/tickets/${inquiryId}/comments`,
    { token: aliceToken },
  );
  assert.equal(aliceComments.status, 200, `Portal comments failed: ${aliceComments.text}`);
  assert.equal(aliceComments.json.total, 1, 'Portal must return ONLY 1 public comment');
  assert.equal(aliceComments.json.items[0].id, pubCommentId);
  assert.equal(aliceComments.json.items[0].visibility, 'public');
  assert.equal(aliceComments.json.items[0].body, publicBody);
  assert.equal(
    aliceComments.text.includes(secretInternalBody),
    false,
    'Internal comment text must never appear in portal response',
  );
  assert.equal(
    aliceComments.text.includes(intCommentId),
    false,
    'Internal comment ID must never appear in portal response',
  );

  const forbiddenSearch = await requestJson(`${WEB_URL}/api/v1/tickets/search`, {
    token: aliceToken,
  });
  assert.equal(forbiddenSearch.status, 403, 'Requester must receive 403 on /api/v1/tickets/search');

  const forbiddenUpload = await requestJson(`${WEB_URL}/api/v1/sync/upload`, {
    method: 'POST',
    token: aliceToken,
    body: { ops: [] },
  });
  assert.equal(forbiddenUpload.status, 403, 'Requester must receive 403 on /api/v1/sync/upload');

  const hiddenIncident = await requestJson(`${WEB_URL}/api/v1/portal/tickets/${incidentId}`, {
    token: aliceToken,
  });
  assert.equal(hiddenIncident.status, 404, 'Requester must not access operator incident via portal');

  // Attachments: S3-compatible storage round trip through Nginx (bodies > 1 MB) and visibility isolation.
  const uploadFile = async (url, token, filename, bytes, fields = {}) => {
    const form = new FormData();
    for (const [name, value] of Object.entries(fields)) {
      form.append(name, value);
    }
    form.append('file', new Blob([bytes], { type: 'text/plain' }), filename);
    return requestJson(url, { method: 'POST', token, body: form });
  };
  const downloadBytes = async (url, token) => {
    const res = await fetch(url, {
      headers: token ? { Authorization: `Bearer ${token}` } : {},
      signal: AbortSignal.timeout(15_000),
    });
    return { status: res.status, headers: res.headers, bytes: Buffer.from(await res.arrayBuffer()) };
  };
  const internalBytes = Buffer.alloc(2 * 1024 * 1024, 'i');
  const publicBytes = Buffer.from(`public evidence ${runId}`);
  const internalUpload = await uploadFile(
    `${WEB_URL}/api/v1/tickets/${inquiryId}/attachments`,
    operatorToken,
    'internal-heap.txt',
    internalBytes,
    { visibility: 'internal' },
  );
  assert.equal(internalUpload.status, 201, `Internal attachment upload failed: ${internalUpload.text}`);
  const publicUpload = await uploadFile(
    `${WEB_URL}/api/v1/tickets/${inquiryId}/attachments`,
    operatorToken,
    'public-evidence.txt',
    publicBytes,
    { visibility: 'public' },
  );
  assert.equal(publicUpload.status, 201, `Public attachment upload failed: ${publicUpload.text}`);

  const opsDownload = await downloadBytes(
    `${WEB_URL}/api/v1/attachments/${internalUpload.json.id}/download`,
    operatorToken,
  );
  assert.equal(opsDownload.status, 200, 'Operator must download internal attachment');
  assert.ok(opsDownload.bytes.equals(internalBytes), 'Downloaded bytes must match uploaded bytes');
  assert.equal(opsDownload.headers.get('x-content-type-options'), 'nosniff');

  const aliceAttachments = await requestJson(
    `${WEB_URL}/api/v1/portal/tickets/${inquiryId}/attachments`,
    { token: aliceToken },
  );
  assert.deepEqual(
    aliceAttachments.json?.items?.map((a) => a.id),
    [publicUpload.json.id],
    'Portal must list only public attachments',
  );
  const portalDl = (id) => `${WEB_URL}/api/v1/portal/tickets/${inquiryId}/attachments/${id}/download`;
  const alicePublic = await downloadBytes(portalDl(publicUpload.json.id), aliceToken);
  assert.equal(alicePublic.status, 200, 'Requester must download public attachment');
  assert.ok(alicePublic.bytes.equals(publicBytes), 'Portal download bytes must match');
  const aliceInternal = await downloadBytes(portalDl(internalUpload.json.id), aliceToken);
  assert.equal(aliceInternal.status, 404, 'Requester must never download internal attachments');
  // Browser downloads go through a short-lived link that a plain <a href> opens without a bearer.
  const aliceLink = await requestJson(`${portalDl(publicUpload.json.id)}-link`, {
    method: 'POST',
    token: aliceToken,
  });
  assert.equal(aliceLink.status, 200, `Portal download link failed: ${aliceLink.text}`);
  const linkDownload = await downloadBytes(`${WEB_URL}${aliceLink.json.url}`);
  assert.equal(linkDownload.status, 200, 'Download link must work without a bearer token');
  assert.ok(linkDownload.bytes.equals(publicBytes), 'Download link bytes must match');
  assert.match(linkDownload.headers.get('content-disposition') ?? '', /^attachment;/);
  const aliceUpload = await uploadFile(
    `${WEB_URL}/api/v1/portal/tickets/${inquiryId}/attachments`,
    aliceToken,
    'alice-screenshot.txt',
    Buffer.from('from alice'),
  );
  assert.equal(aliceUpload.status, 201, `Portal attachment upload failed: ${aliceUpload.text}`);
  assert.equal(aliceUpload.json.visibility, 'public');

  // Chunked multipart attachments (> 5 MiB streamed through Nginx without request buffering).
  const sha256Hex = (buf) => createHash('sha256').update(buf).digest('hex');
  const putPart = (url, token, chunk) =>
    requestJson(url, {
      method: 'PUT',
      token,
      headers: { 'Content-Type': 'application/octet-stream' },
      body: chunk,
      signal: AbortSignal.timeout(30_000),
    });

  // Legacy single-POST must reject payloads exceeding single_upload_max_bytes with 413.
  const overSinglePost = await uploadFile(
    `${WEB_URL}/api/v1/tickets/${inquiryId}/attachments`,
    operatorToken,
    'too-large-single.bin',
    Buffer.alloc(attachmentPartBytes + 1, 0x41),
    { visibility: 'internal' },
  );
  assert.equal(overSinglePost.status, 413, 'Single-POST > 5 MiB must return 413');

  // Operator 2-part internal upload (5 MiB + 123,456 bytes) + early-reject drain checks through Nginx.
  const opsPart1 = randomBytes(attachmentPartBytes);
  const opsPart2 = randomBytes(123_456);
  const opsMultipartBytes = Buffer.concat([opsPart1, opsPart2]);
  const opsMultipartSha = sha256Hex(opsMultipartBytes);

  const opsSession = await requestJson(`${WEB_URL}/api/v1/tickets/${inquiryId}/attachments/uploads`, {
    method: 'POST',
    token: operatorToken,
    body: {
      filename: `ops-multipart-${runId}.bin`,
      content_type: 'application/octet-stream',
      size_bytes: opsMultipartBytes.length,
      visibility: 'internal',
    },
  });
  assert.equal(opsSession.status, 201, `Operator multipart init failed: ${opsSession.text}`);
  const opsUploadId = opsSession.json.upload_id;
  assert.equal(opsSession.json.total_parts, 2);

  // Full 5 MiB early rejections through Nginx (proxy_request_buffering off) must return real JSON
  // errors rather than 502 Bad Gateway or client write timeouts.
  const badTokenPart = await putPart(
    `${WEB_URL}/api/v1/attachments/uploads/${opsUploadId}/parts/1`,
    'invalid.jwt.token',
    opsPart1,
  );
  assert.equal(badTokenPart.status, 401, `Invalid token part must return 401, got ${badTokenPart.status}`);

  const outOfOrderPart = await putPart(
    `${WEB_URL}/api/v1/attachments/uploads/${opsUploadId}/parts/2`,
    operatorToken,
    opsPart1,
  );
  assert.equal(outOfOrderPart.status, 409, `Out-of-order part must return 409, got ${outOfOrderPart.status}`);

  const oversizedPart = await putPart(
    `${WEB_URL}/api/v1/attachments/uploads/${opsUploadId}/parts/1`,
    operatorToken,
    Buffer.alloc(attachmentPartBytes + 64 * 1024, 0x66),
  );
  assert.equal(oversizedPart.status, 413, `Oversized part must return 413, got ${oversizedPart.status}`);

  const opsPut1 = await putPart(
    `${WEB_URL}/api/v1/attachments/uploads/${opsUploadId}/parts/1`,
    operatorToken,
    opsPart1,
  );
  assert.equal(opsPut1.status, 200, `Operator part 1 failed: ${opsPut1.text}`);
  assert.equal(opsPut1.json.next_part_number, 2);

  // Idempotent retry of part 1 with identical bytes.
  const opsPut1Retry = await putPart(
    `${WEB_URL}/api/v1/attachments/uploads/${opsUploadId}/parts/1`,
    operatorToken,
    opsPart1,
  );
  assert.equal(opsPut1Retry.status, 200, `Operator part 1 retry failed: ${opsPut1Retry.text}`);
  assert.equal(opsPut1Retry.json.next_part_number, 2);

  const opsPut2 = await putPart(
    `${WEB_URL}/api/v1/attachments/uploads/${opsUploadId}/parts/2`,
    operatorToken,
    opsPart2,
  );
  assert.equal(opsPut2.status, 200, `Operator part 2 failed: ${opsPut2.text}`);
  assert.equal(opsPut2.json.next_part_number, 3);

  const opsComplete = await requestJson(
    `${WEB_URL}/api/v1/attachments/uploads/${opsUploadId}/complete`,
    { method: 'POST', token: operatorToken },
  );
  assert.equal(opsComplete.status, 201, `Operator multipart complete failed: ${opsComplete.text}`);
  assert.equal(opsComplete.json.id, opsUploadId);
  assert.equal(opsComplete.json.sha256, opsMultipartSha);
  assert.equal(opsComplete.json.visibility, 'internal');

  const opsCompleteRetry = await requestJson(
    `${WEB_URL}/api/v1/attachments/uploads/${opsUploadId}/complete`,
    { method: 'POST', token: operatorToken },
  );
  assert.equal(opsCompleteRetry.status, 201, 'Idempotent complete retry must return 201');
  assert.equal(opsCompleteRetry.json.sha256, opsMultipartSha);

  const opsMultipartDl = await downloadBytes(
    `${WEB_URL}/api/v1/attachments/${opsUploadId}/download`,
    operatorToken,
  );
  assert.equal(opsMultipartDl.status, 200);
  assert.ok(opsMultipartDl.bytes.equals(opsMultipartBytes), 'Operator multipart download bytes must match');
  assert.equal(opsMultipartDl.headers.get('x-content-type-options'), 'nosniff');

  const aliceInternalMultipart = await downloadBytes(portalDl(opsUploadId), aliceToken);
  assert.equal(aliceInternalMultipart.status, 404, 'Requester must not download internal multipart attachment');

  // Portal 2-part public upload (5 MiB + 777 bytes) + cross-workspace isolation.
  const portalPart1 = randomBytes(attachmentPartBytes);
  const portalPart2 = randomBytes(777);
  const portalMultipartBytes = Buffer.concat([portalPart1, portalPart2]);
  const portalMultipartSha = sha256Hex(portalMultipartBytes);

  const portalSession = await requestJson(
    `${WEB_URL}/api/v1/portal/tickets/${inquiryId}/attachments/uploads`,
    {
      method: 'POST',
      token: aliceToken,
      body: {
        filename: `alice-multipart-${runId}.bin`,
        content_type: 'application/octet-stream',
        size_bytes: portalMultipartBytes.length,
      },
    },
  );
  assert.equal(portalSession.status, 201, `Portal multipart init failed: ${portalSession.text}`);
  const portalUploadId = portalSession.json.upload_id;

  const opCrossWorkspace = await requestJson(
    `${WEB_URL}/api/v1/attachments/uploads/${portalUploadId}`,
    { token: operatorToken },
  );
  assert.equal(opCrossWorkspace.status, 404, 'Operator must not access portal upload session');

  const reqCrossWorkspace = await requestJson(
    `${WEB_URL}/api/v1/attachments/uploads/${portalUploadId}`,
    { token: aliceToken },
  );
  assert.equal(reqCrossWorkspace.status, 403, 'Requester must receive 403 on operator upload route');

  assert.equal(
    (await putPart(`${WEB_URL}/api/v1/portal/attachments/uploads/${portalUploadId}/parts/1`, aliceToken, portalPart1)).status,
    200,
  );
  assert.equal(
    (await putPart(`${WEB_URL}/api/v1/portal/attachments/uploads/${portalUploadId}/parts/2`, aliceToken, portalPart2)).status,
    200,
  );
  const portalComplete = await requestJson(
    `${WEB_URL}/api/v1/portal/attachments/uploads/${portalUploadId}/complete`,
    { method: 'POST', token: aliceToken },
  );
  assert.equal(portalComplete.status, 201, `Portal multipart complete failed: ${portalComplete.text}`);
  assert.equal(portalComplete.json.visibility, 'public');
  assert.equal(portalComplete.json.sha256, portalMultipartSha);

  const aliceMultipartDl = await downloadBytes(portalDl(portalUploadId), aliceToken);
  assert.equal(aliceMultipartDl.status, 200);
  assert.ok(aliceMultipartDl.bytes.equals(portalMultipartBytes), 'Portal multipart download bytes must match');

  // Explicit abort cleans up session and S3 multipart upload.
  const abortSession = await requestJson(`${WEB_URL}/api/v1/tickets/${inquiryId}/attachments/uploads`, {
    method: 'POST',
    token: operatorToken,
    body: {
      filename: 'abort-me.bin',
      content_type: 'application/octet-stream',
      size_bytes: attachmentPartBytes + 4096,
      visibility: 'internal',
    },
  });
  assert.equal(abortSession.status, 201);
  const abortId = abortSession.json.upload_id;
  assert.equal(
    (await putPart(`${WEB_URL}/api/v1/attachments/uploads/${abortId}/parts/1`, operatorToken, opsPart1)).status,
    200,
  );
  assert.equal(
    (await requestJson(`${WEB_URL}/api/v1/attachments/uploads/${abortId}`, { method: 'DELETE', token: operatorToken })).status,
    204,
  );
  assert.equal(
    (await requestJson(`${WEB_URL}/api/v1/attachments/uploads/${abortId}`, { token: operatorToken })).status,
    404,
  );

  console.log(
    '[PASS 6/10] Requester isolation (public-only comments, single & multipart attachments, 403/404 boundaries) verified',
  );

  // ---------------------------------------------------------------------------
  // 7. Search, Close & Reopen + Audit Log
  // ---------------------------------------------------------------------------
  const searchRes = await requestJson(
    `${WEB_URL}/api/v1/tickets/search?q=ticket_key:eq:${encodeURIComponent(incKey)}`,
    { token: operatorToken },
  );
  assert.equal(searchRes.status, 200, `Ticket search failed: ${searchRes.text}`);
  assert.ok(
    searchRes.json?.items?.some((item) => item.id === incidentId && item.ticket_key === incKey),
    'Search must find the incident by ticket_key',
  );

  const closeRes = await requestJson(`${WEB_URL}/api/v1/sync/upload`, {
    method: 'POST',
    token: operatorToken,
    body: {
      request_id: uuidv7(),
      ops: [
        {
          op: 'PATCH',
          table: 'tickets',
          id: incidentId,
          expected_version: 3,
          previous: { version: 3, status: 'new' },
          data: { status: 'closed' },
        },
      ],
    },
  });
  assert.equal(closeRes.status, 200, `Closing ticket failed: ${closeRes.text}`);

  const closedDetail = await requestJson(`${WEB_URL}/api/v1/tickets/${incidentId}`, {
    token: operatorToken,
  });
  assert.equal(closedDetail.status, 200);
  assert.equal(closedDetail.json?.ticket?.status, 'closed');
  assert.ok(closedDetail.json?.ticket?.closed_at, 'closed_at must be populated on close');

  const reopenRes = await requestJson(`${WEB_URL}/api/v1/tickets/${incidentId}/reopen`, {
    method: 'POST',
    token: operatorToken,
  });
  assert.equal(reopenRes.status, 200, `Reopen failed: ${reopenRes.text}`);
  assert.equal(reopenRes.json?.status, 'in_progress');
  assert.equal(reopenRes.json?.closed_at, null);
  assert.equal(reopenRes.json?.is_archived, false);

  const auditRes = await requestJson(`${WEB_URL}/api/v1/tickets/${incidentId}/audit-logs`, {
    token: operatorToken,
  });
  assert.equal(auditRes.status, 200, `Audit logs fetch failed: ${auditRes.text}`);
  assert.ok(
    auditRes.json?.items?.some((entry) => entry.action === 'reopened'),
    'Audit logs must contain an entry with action "reopened"',
  );

  // Confirm live logical replication streams the reopened incident to PowerSync operator_active
  let replicatedIncident = false;
  for (let attempt = 0; attempt < 10 && !replicatedIncident; attempt += 1) {
    const streamSnap = await readPowerSyncLines(`${WEB_URL}/powersync/sync/stream`, operatorToken, {
      maxLines: 200,
      timeoutMs: 8_000,
    });
    assert.equal(streamSnap.status, 200);
    replicatedIncident = streamSnap.lines.some(
      (line) =>
        'data' in line &&
        typeof line.data?.bucket === 'string' &&
        line.data.bucket.includes('operator_active') &&
        Array.isArray(line.data.data) &&
        line.data.data.some(
          (row) => row.object_type === 'tickets' && row.object_id === incidentId,
        ),
    );
    if (!replicatedIncident) {
      await new Promise((resolve) => setTimeout(resolve, 300));
    }
  }
  assert.ok(
    replicatedIncident,
    `PowerSync operator_active stream must replicate reopened ticket ${incKey} (${incidentId})`,
  );
  console.log('[PASS 7/10] Search, close, reopen, audit log & live replication verified');

  // ---------------------------------------------------------------------------
  // 8. Ticket queue sync isolation (global, own-group, and admin buckets)
  // ---------------------------------------------------------------------------
  async function createOperatorSession(label) {
    const email = `e2e-queue-${label}-${runId}@example.com`;
    const password = 'queue-e2e-password-123';
    const created = await requestJson(`${WEB_URL}/api/v1/users`, {
      method: 'POST',
      token: adminToken,
      body: { email, display_name: `E2E Queue ${label}`, password, role: 'operator' },
    });
    assert.equal(created.status, 201, `Creating ${label} operator failed: ${created.text}`);
    const login = await requestJson(`${WEB_URL}/api/v1/auth/login`, {
      method: 'POST',
      body: { tenant: 'default', email, password },
    });
    assert.equal(login.status, 200, `${label} operator login failed: ${login.text}`);
    return { id: created.json.id, token: login.json.access_token };
  }

  async function syncedQueueIds(token) {
    const stream = await readPowerSyncLines(`${WEB_URL}/powersync/sync/stream`, token, {
      maxLines: 500,
      timeoutMs: 8_000,
    });
    assert.equal(stream.status, 200, `PowerSync stream failed: ${stream.rawError}`);
    return new Set(
      stream.lines.flatMap((line) =>
        (line.data?.data ?? [])
          .filter((row) => row.object_type === 'ticket_queues' && row.op === 'PUT')
          .map((row) => row.object_id),
      ),
    );
  }

  const queueMember = await createOperatorSession('member');
  const queueOutsider = await createOperatorSession('outsider');
  const queueGroupRes = await requestJson(`${WEB_URL}/api/v1/user-groups`, {
    method: 'POST',
    token: adminToken,
    body: { name: `E2E Queue Group ${runId}`, slug: `e2e-queue-${runId}`.toLowerCase() },
  });
  assert.equal(queueGroupRes.status, 201, `Creating queue group failed: ${queueGroupRes.text}`);
  const queueGroupId = queueGroupRes.json.id;
  const addMemberRes = await requestJson(
    `${WEB_URL}/api/v1/user-groups/${queueGroupId}/members/${queueMember.id}`,
    { method: 'PUT', token: adminToken },
  );
  assert.equal(addMemberRes.status, 200, `Adding queue group member failed: ${addMemberRes.text}`);

  const createQueue = async (body) => {
    const res = await requestJson(`${WEB_URL}/api/v1/ticket-queues`, {
      method: 'POST',
      token: adminToken,
      body,
    });
    assert.equal(res.status, 201, `Creating ticket queue failed: ${res.text}`);
    return res.json.id;
  };
  const globalQueueId = await createQueue({ name: `E2E global ${runId}` });
  const groupQueueId = await createQueue({ name: `E2E group ${runId}`, group_id: queueGroupId });

  const expectedQueues = [
    ['admin', adminToken, true],
    ['member', queueMember.token, true],
    ['outsider', queueOutsider.token, false],
  ];
  for (const [label, token, seesGroupQueue] of expectedQueues) {
    let ids = new Set();
    for (let attempt = 0; attempt < 10; attempt += 1) {
      ids = await syncedQueueIds(token);
      if (ids.has(globalQueueId) && (!seesGroupQueue || ids.has(groupQueueId))) {
        break;
      }
      await new Promise((resolve) => setTimeout(resolve, 300));
    }
    assert.ok(ids.has(globalQueueId), `${label} must sync the global queue`);
    assert.equal(
      ids.has(groupQueueId),
      seesGroupQueue,
      `${label} ${seesGroupQueue ? 'must' : 'must not'} sync the group queue`,
    );
  }
  console.log('[PASS 8/10] Ticket queue sync isolation (global, group member, outsider, admin) verified');

  // ---------------------------------------------------------------------------
  // 9. Ticket watchers (sync upload + replication) and portal participants
  // ---------------------------------------------------------------------------
  const watcherRowId = uuidv7();
  const watchRes = await requestJson(`${WEB_URL}/api/v1/sync/upload`, {
    method: 'POST',
    token: queueMember.token,
    body: {
      ops: [
        {
          op: 'PUT',
          table: 'ticket_watchers',
          id: watcherRowId,
          data: { ticket_id: inquiryId, user_id: queueMember.id, role: 'watcher' },
        },
      ],
    },
  });
  assert.equal(watchRes.status, 200, `Watching a ticket failed: ${watchRes.text}`);
  let watcherReplicated = false;
  for (let attempt = 0; attempt < 10 && !watcherReplicated; attempt += 1) {
    const stream = await readPowerSyncLines(`${WEB_URL}/powersync/sync/stream`, adminToken, {
      maxLines: 500,
      timeoutMs: 8_000,
    });
    watcherReplicated = stream.lines.some((line) =>
      (line.data?.data ?? []).some(
        (row) => row.object_type === 'ticket_watchers' && row.object_id === watcherRowId,
      ),
    );
    if (!watcherReplicated) {
      await new Promise((resolve) => setTimeout(resolve, 300));
    }
  }
  assert.ok(watcherReplicated, 'PowerSync must replicate the new ticket_watchers row');

  const carolEmail = `e2e-carol-${runId}@example.com`.toLowerCase();
  const carolPassword = 'carol-e2e-password-123';
  const createCarol = await requestJson(`${WEB_URL}/api/v1/users`, {
    method: 'POST',
    token: adminToken,
    body: { email: carolEmail, display_name: 'Carol E2E', password: carolPassword, role: 'requester' },
  });
  assert.equal(createCarol.status, 201, `Creating Carol failed: ${createCarol.text}`);
  const carolLogin = await requestJson(`${WEB_URL}/api/v1/auth/login`, {
    method: 'POST',
    body: { tenant: 'default', email: carolEmail, password: carolPassword },
  });
  assert.equal(carolLogin.status, 200, `Carol login failed: ${carolLogin.text}`);
  const carolToken = carolLogin.json.access_token;
  const sharedTicketUrl = `${WEB_URL}/api/v1/portal/tickets/${inquiryId}`;

  const carolBefore = await requestJson(sharedTicketUrl, { token: carolToken });
  assert.equal(carolBefore.status, 404, 'Carol must not see Alice\'s ticket before it is shared');
  const shareRes = await requestJson(`${sharedTicketUrl}/participants`, {
    method: 'POST',
    token: aliceToken,
    body: { email: carolEmail.toUpperCase() },
  });
  assert.equal(shareRes.status, 201, `Sharing Alice's ticket failed: ${shareRes.text}`);
  const carolList = await requestJson(`${WEB_URL}/api/v1/portal/tickets`, { token: carolToken });
  assert.ok(
    carolList.json?.items?.some((t) => t.id === inquiryId),
    'Carol must see the shared ticket in her portal list',
  );
  const carolDetail = await requestJson(sharedTicketUrl, { token: carolToken });
  assert.equal(carolDetail.status, 200, `Carol detail failed: ${carolDetail.text}`);
  const carolComments = await requestJson(`${sharedTicketUrl}/comments`, { token: carolToken });
  assert.equal(carolComments.status, 200, `Carol comments failed: ${carolComments.text}`);
  assert.ok(
    carolComments.json.items.every((c) => c.visibility === 'public'),
    'Participants must only see public comments',
  );
  const carolCancel = await requestJson(`${sharedTicketUrl}/cancel`, {
    method: 'POST',
    token: carolToken,
  });
  assert.equal(carolCancel.status, 404, 'Participants must not cancel the ticket');
  const unshareRes = await requestJson(
    `${sharedTicketUrl}/participants/${shareRes.json.id}`,
    { method: 'DELETE', token: aliceToken },
  );
  assert.equal(unshareRes.status, 204, `Unsharing failed: ${unshareRes.text}`);
  const carolAfter = await requestJson(sharedTicketUrl, { token: carolToken });
  assert.equal(carolAfter.status, 404, 'Carol must lose access once unshared');
  console.log('[PASS 9/10] Ticket watcher replication and portal participant sharing verified');

  // ---------------------------------------------------------------------------
  // 10. Static SPA & Portal Bundle Isolation (Served by kinet-web Nginx)
  // ---------------------------------------------------------------------------
  const rootRes = await fetch(`${WEB_URL}/`, { signal: AbortSignal.timeout(10_000) });
  assert.equal(rootRes.status, 200, 'GET / from kinet-web must return 200');
  assert.match(rootRes.headers.get('content-type') ?? '', /text\/html/);
  const rootHtml = await rootRes.text();
  assert.match(rootHtml, /<div id="root"><\/div>/);

  const portalRouteRes = await fetch(`${WEB_URL}/portal`, { signal: AbortSignal.timeout(10_000) });
  assert.equal(portalRouteRes.status, 200, 'SPA fallback GET /portal must return 200 HTML');
  assert.match(portalRouteRes.headers.get('content-type') ?? '', /text\/html/);

  const entryMatch = rootHtml.match(/src="(\/assets\/index-[^"]+\.js)"/);
  assert.ok(entryMatch, `index.html must reference /assets/index-*.js; got:\n${rootHtml}`);
  const entryAssetPath = entryMatch[1];

  const entryGraph = await fetchReachableJsGraph([entryAssetPath]);
  const entryCode = entryGraph.get(entryAssetPath);
  assert.ok(entryCode, 'Entry bundle code must be loaded');

  const portalMatch = entryCode.match(/(?:assets\/|\.\/)(PortalApp-[^"']+\.js)/);
  assert.ok(portalMatch, 'Entry chunk must lazily reference PortalApp-*.js');
  const portalAssetPath = `/assets/${portalMatch[1]}`;

  const opsMatch = entryCode.match(/(?:assets\/|\.\/)(OpsApp-[^"']+\.js)/);
  assert.ok(opsMatch, 'Entry chunk must lazily reference OpsApp-*.js');

  const portalGraph = await fetchReachableJsGraph([portalAssetPath]);
  for (const [assetPath, code] of new Map([...entryGraph, ...portalGraph])) {
    assert.doesNotMatch(
      assetPath,
      /powersync|wa-sqlite|WASQLite|OpsApp/i,
      `Portal/entry static graph must not import ${assetPath}`,
    );
    const sanitized = assetPath === entryAssetPath ? stripViteMapDeps(code) : code;
    assert.doesNotMatch(sanitized, /powersync/i, `${assetPath} must not reference powersync`);
    assert.doesNotMatch(sanitized, /wa-sqlite/i, `${assetPath} must not reference wa-sqlite`);
    assert.equal(sanitized.includes('WASQLite'), false, `${assetPath} must not reference WASQLite`);
    if (assetPath !== entryAssetPath) {
      assert.doesNotMatch(sanitized, /OpsApp/, `${assetPath} must not reference OpsApp`);
    }
  }
  console.log(
    `[PASS 10/10] Static SPA (${entryAssetPath}) & portal bundle isolation (${portalAssetPath}) verified`,
  );
  console.log('ALL 10 E2E CHECKS PASSED');
}

run().catch((err) => {
  console.error('E2E verification FAILED:', err);
  process.exitCode = 1;
});
