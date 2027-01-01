---
title: Authentication & JWKS
description: Local Argon2id authentication, short-lived RS256 JWTs, refresh token rotation, zero-downtime key rotation, and OIDC extensibility.
---

# Authentication & JWKS

kinet uses asymmetric **RS256** JWTs published through a standard RFC 7517 JWKS endpoint (`/.well-known/jwks.json`). Both `kinet-api` and PowerSync Service verify tokens using the same public keys, keeping authentication stateless and cleanly separated from domain authorization.

## Token architecture

| Token | Storage & Transport | Lifetime | Purpose |
|---|---|---|---|
| **Access token (RS256 JWT)** | Held in browser memory; sent as `Authorization: Bearer <token>` | Up to 15 minutes (`JWT_ACCESS_TTL_SECS`, default `900`) | Authenticates API requests (`aud: kinet-api`) and—for `operator`, `admin`, and `super_admin` sessions only—PowerSync sync streams (`aud: kinet-powersync`). `requester` tokens carry only `aud: kinet-api` and are rejected by PowerSync. Carries `sub`, `iss`, `aud`, `exp`, `kinet_role`, `kinet_tenant`, and a per-user token version (`tv`). On every API request, `kinet-api` checks that the account and tenant are still active, the role and token version still match, and any `kinet_impersonation` is still in progress. |
| **Refresh token (opaque)** | `kinet_refresh` `HttpOnly; SameSite=Lax; Path=/api/v1/auth` cookie (`Secure` when `COOKIE_SECURE=true`) | 30 days (`REFRESH_TTL_DAYS`, default `30`) | Rotated on every refresh; stored server-side only as a SHA-256 hash. |
| **MCP tokens (opaque)** | Held by the connected AI app; sent to `/mcp` as `Authorization: Bearer <token>` | Access: like the JWT. Refresh: `REFRESH_TTL_DAYS`, renewed on every use | Let an [AI agent](../guides/ai-agents.md) act as the user at `/mcp` only; the REST API and PowerSync reject them. Stored only as SHA-256 hashes. |
| **API keys (opaque)** | Held by a script or monitoring tool; sent as `Authorization: Bearer kinet_…` | Until revoked, or the expiry an administrator sets | Call the REST endpoints that the key's [scopes](../guides/integrations.md#scopes) allow; PowerSync and `/mcp` reject them. Stored only as SHA-256 hashes. |

Passwords for local accounts are hashed with **Argon2id**.

## Brute-force protection and hashing limits {#brute-force-protection}

To protect accounts against online password guessing and prevent unauthenticated sign-in bursts from exhausting memory:

- **Failed sign-in lockout**: `kinet-api` tracks failed sign-in attempts per account (tenant and email) and per client IP address. Once the configured threshold is reached (default `5` failures per account or `20` per IP within 15 minutes), further attempts are blocked with HTTP `429 Too Many Requests` and a `Retry-After` header. Continued failures within the window double the lockout duration progressively up to the configured cap (default 1 hour). A successful sign-in clears that account's failure counter (when two-factor authentication is required, the counter is cleared only after the 6-digit verification code succeeds). Entering a wrong current password when changing your own password or changing two-factor authentication counts as a failed sign-in too. Lockouts apply identically for nonexistent accounts and tenants so responses do not disclose whether an account exists.
- **Bounded Argon2id concurrency**: Simultaneous Argon2id hashing and verification operations are capped (default `4`). If all slots remain busy past the configured wait timeout, requests fail fast with HTTP `503 Service Unavailable` and a `Retry-After` header.

See [Sign-in rate limiting and password hashing](../operations/configuration.md#sign-in-rate-limiting) for all tunable environment variables, including `TRUSTED_PROXY_HOPS` when running behind a reverse proxy or CDN.

## Two-factor authentication (TOTP MFA) {#two-factor-authentication}

kinet supports time-based one-time password (TOTP) two-factor authentication for password sign-in. It works with standard authenticator apps that generate 6-digit, 30-second codes, including Google Authenticator, Microsoft Authenticator, and FreeOTP.

- **Two-step password sign-in**: After you enter a valid password, accounts that have two-factor authentication enabled—or that belong to a tenant where administrators require it—proceed to a 5-minute verification step. Enter the current 6-digit code from your authenticator app and click **Verify & Sign In** to finish signing in. Inactive accounts and inactive tenants are rejected immediately after the password check without prompting for a verification code.
- **First-time enrollment**: When an account requires two-factor authentication but does not yet have an authenticator app registered, the sign-in screen shows **Set up two-factor authentication** with a QR code and a copyable **Manual setup key**. Scan the QR code (or enter the key manually) in your authenticator app and submit a valid 6-digit code. The authenticator app is saved only after that code is verified.
- **Expired or interrupted verification**: If the 5-minute verification window expires—or if your password is changed or your authenticator app is reset while you are signing in—kinet returns you to the password form to start again. Select **Back** at any time to cancel verification and return to the password form.
- **Replay protection and lockout integration**: Each 6-digit verification code can be used only once. Invalid or replayed codes keep you on the verification step while your account is unlocked and count toward the same progressive failed-login lockout as wrong passwords. A valid password alone does not clear the account's failed-attempt counter until the verification code succeeds.
- **Remember this device for 30 days**: Check **Remember this device for 30 days** during verification to store an encrypted, `HttpOnly` browser cookie on that browser. While valid, the same browser skips the 6-digit code prompt across sign-outs for 30 days. Remembered devices never bypass first-time enrollment and are automatically invalidated whenever the user's password is changed or reset, two-factor authentication is disabled, or a new authenticator app is registered or reset.

Users manage voluntary enrollment from their **Profile** page (see [Operator Workbench](../guides/operator-workbench.md#two-factor-authentication) and [Requester Portal](../guides/requester-portal.md#two-factor-authentication)). Tenant administrators can manage per-user status, reset lost authenticators, and enforce MFA tenant-wide (see [Administration](../guides/administration.md#security)), while super administrators manage tenant enforcement and their own account from [Platform administration](../guides/platform-administration.md#super-admin-mfa).

## Self-service sign-up {#sign-up}

When [sign-up](../concepts/tenants.md#sign-up) is enabled, the submitted form is stored until its email address is confirmed. It holds no password: only someone who opens the confirmation link can choose one, so nobody can prepare an account for another person's address and keep access to it. The confirmation link holds a random token that works once, within 24 hours, and is stored only as a SHA-256 hash. It sits in the part of the link after `#`, which browsers do not send to servers, so it does not appear in access logs. Completing the sign-up creates the tenant and its admin together and starts a normal session. A session already open in that browser is revoked, and an impersonation it carried ends.

## Refresh token rotation & reuse detection

Every call to refresh a session issues a new refresh token and revokes the previous one. If a previously revoked refresh token is presented again—either to refresh or during sign-out—kinet treats it as possible token theft and immediately revokes **all** active refresh tokens and outstanding API access tokens for that user, forcing a clean sign-in. If sign-out cannot reach the server (for example while offline), the browser clears its local session, shows a warning, and automatically retries server-side sign-out before attempting any session refresh on the next load.

Active refresh tokens and API access tokens are also revoked immediately whenever an administrator:

- Deactivates a user
- Downgrades a user's role
- Resets a user's password
- Resets a user's two-factor authentication (**Reset 2FA**)
- Disables a tenant (which also ends active impersonations of that tenant's users)
- Runs a `seed-*` command for an existing account

When users change their own password on the **Profile** page, all their sessions and access tokens are revoked in the same way, and the browser that made the change receives a new session. The current password is required, and the change is rejected during an impersonation.

```mermaid
sequenceDiagram
  participant Browser
  participant API as kinet-api
  participant PS as PowerSync Service

  Browser->>API: POST /api/v1/auth/login (tenant, email, password)
  API-->>Browser: RS256 access token + Set-Cookie: kinet_refresh (HttpOnly)
  Browser->>PS: Connect /powersync/ (Bearer access token)
  PS->>API: GET /.well-known/jwks.json (cached public keys)
  PS-->>Browser: Authorized sync stream (operator/admin only)
```

## OAuth 2.1 for MCP clients {#mcp-oauth}

kinet is its own OAuth 2.1 authorization server for the [MCP endpoint](../guides/ai-agents.md). It is on when `APP_BASE_URL` is set, which is also the issuer.

- **Discovery**: An unauthenticated request to `/mcp` gets a `401` that points to `/.well-known/oauth-protected-resource/mcp` (RFC 9728), which in turn names the authorization server described at `/.well-known/oauth-authorization-server` (RFC 8414).
- **Clients** identify themselves with a Client ID Metadata Document. `kinet-api` downloads it over HTTPS, without following redirects, and only from the hosts in `MCP_CLIENT_HOSTS`, so it needs outbound access to them. Redirect addresses must match the document exactly, except for the port of an app on the user's own computer.
- **Consent**: The signed-in user confirms each connection at `/oauth/authorize`, a page that cannot be embedded in other sites.
- **Codes and tokens**: PKCE with `S256` is mandatory. Authorization codes work once, within 60 seconds. Refresh tokens rotate on every use. If a code is replayed, or a refresh token more than 30 seconds after its first use, the whole connection ends.
- **Revocation**: Everything that revokes a user's sessions also ends their connections. Users can end single ones on their **Profile** page. The user's current role and status are checked on every request, so a [higher role](../guides/ai-agents.md#role-changes) applies to existing connections without new consent.

## Zero-downtime RS256 key rotation

Each RSA keypair published in `/.well-known/jwks.json` receives a deterministic RFC 7638 thumbprint `kid`. To rotate signing keys without disconnecting users:

1. Generate a new RSA >=2048-bit PKCS#8 private key.
2. Set `JWT_SECONDARY_PUBLIC_KEY_PEM` to the **current** (outgoing) public key.
3. Update `JWT_PRIVATE_KEY_PEM` to the **new** private key (and update `JWT_PUBLIC_KEY_PEM` if you set it explicitly).
4. Roll out the updated `kinet-api` configuration. During this overlap window, `kinet-api` signs new tokens with the new key while publishing **both** keys in `/.well-known/jwks.json` and accepting both keys during verification.
5. Wait at least `JWT_ACCESS_TTL_SECS` (maximum 15 minutes) plus PowerSync's JWKS cache interval so all tokens signed with the old key expire naturally.
6. Remove `JWT_SECONDARY_PUBLIC_KEY_PEM` and roll out again.

## External OIDC extensibility

kinet's authentication boundary is designed so an external OpenID Connect (OIDC) identity provider—such as Keycloak, Okta, or Microsoft Entra ID—can be integrated without rewriting ticket authorization or PowerSync sync rules:

- The database already includes a `user_identities (provider, subject)` mapping table linking external IdP subjects to internal user records.
- PowerSync authenticates clients purely via standard `jwks_uri` + `audience` + `kinet_role` JWT claims, making it independent of how the token was issued.
- Downstream ticket, portal, and admin permissions authorize against the resolved user role rather than local password state.
