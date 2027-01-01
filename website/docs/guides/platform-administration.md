---
title: Platform administration
description: Create and disable tenants, browse a tenant read-only, impersonate its users, configure outbound email, and manage sign-up CAPTCHA as a super admin.
---

# Platform administration

A **super admin** (`super_admin` role) runs the deployment as a whole. The account belongs to no [tenant](../concepts/tenants.md) and works in its own workspace, `/platform`. Create one from the command line (see [Initial setup](../getting-started/initial-setup.md#seeding-a-super-admin)), then sign in with the **Tenant** field left empty.

## Tenants {#tenants}

**Tenants** lists every tenant with its user count, status, and **MFA** policy (**Required** or **Optional**). Select a column header to sort or filter the list (including filtering **MFA** by **Required** or **Optional**). Sorting and filtering cover all tenants, and the list shows 25 of them per page. The user list of a tenant and **Impersonation History** work the same way.

- **New Tenant** creates a tenant with the built-in ticket fields and its first admin, who then adds the other accounts. The tenant name is typed at sign-in and cannot be changed later. The display name can. If the deployment sets a [tenant limit](../operations/configuration.md), creating a tenant fails once it is reached.
- Organizations can also create their own tenant when [sign-up](../getting-started/initial-setup.md#sign-up) is turned on. Such tenants appear in the same list.
- Open a tenant to rename it, to toggle **Require multi-factor authentication**, to disable or enable it, and to find its users. **Find a user** searches names and email addresses together.
- **Require multi-factor authentication** takes effect at the next password sign-in: existing active sessions remain signed in, members without an authenticator app must enroll the next time they sign in with their password, and members cannot disable two-factor authentication on their **Profile** page while enforcement is enabled.
- **Disable Tenant** blocks sign-in for all of the tenant's users. Those already signed in lose access within 15 minutes. No data is deleted.

## Browsing a tenant {#browsing-a-tenant}

Choose a tenant in the **Browse tenant** menu in the header to open its Operator Workbench. You see what the tenant's admins see, but read-only: controls that change data are hidden, and the server rejects changes. A strip at the top of the page names the tenant. Pick another tenant to switch, or **No tenant** to return. If you go back to `/platform` with a tenant still selected, **Open workbench** next to the menu opens it again.

## Impersonating a user {#impersonating-a-user}

To make changes, or to see exactly what one person sees, open the tenant and select **Impersonate** next to an active user. You get that user's workspace and permissions, and a strip at the top shows whom you are acting as. **Stop impersonating** brings you back. If some of your changes have not reached the server yet, a warning appears first, because stopping discards them.

- Changes are saved under the impersonated user's name, in ticket history too.
- **Impersonation History** records who acted as whom, and from when to when. Compare it with the time of a change to find who made it. The newest entries come first.
- Once an impersonation ends, no more changes can be made through it, not even from another browser tab.
- Signing out also ends the impersonation. So does disabling the user or their tenant, within 15 minutes.
- Super admins cannot be impersonated.
- You cannot change the impersonated user's password or two-factor authentication setting.

Leaving a tenant or an impersonation removes the tenant's data from your browser.

## Super admin two-factor authentication {#super-admin-mfa}

Super administrators are unaffected by any tenant's **Require multi-factor authentication** setting and manage their own two-factor authentication from **Profile** (`/platform/profile`). See [Two-factor authentication (TOTP MFA)](../architecture/authentication.md#two-factor-authentication) for how enrollment, verification, and remembered devices work.

If a super administrator loses access to their authenticator app, re-run `kinet-api seed-super-admin` from the server command line (see [Initial setup](../getting-started/initial-setup.md#seeding-a-super-admin)). Re-running the command resets the super admin's password, revokes active sessions, clears the stored authenticator and remembered devices, and prompts them to enroll a new authenticator app at their next sign-in.

## Email delivery {#email-delivery}

Open **Email Delivery** to configure outbound SMTP email notifications and send test messages. One configuration serves every tenant. Each tenant's admins follow their own emails in the [Delivery Queue](./administration.md#delivery-queue).

### SMTP Settings

Use **Outbound SMTP Relay** to connect kinet to an SMTP server:

- **Enable email notifications**: Master switch controlling whether new outbound email deliveries are queued and sent. Disabling it keeps in-app notifications active while pausing email queuing and delivery.
- **SMTP Host** and **SMTP Port**: Relay hostname or IP address and TCP port (`1`–`65535`, default `587`).
- **Security**: Choose `STARTTLS` (default), `SSL/TLS`, or `None`.
- **SMTP Username** and **SMTP Password**: Optional relay authentication credentials. Saved passwords are encrypted at rest and never sent back to the browser; when a password is stored, the input shows a `Saved` placeholder. Leaving it blank preserves the existing password for metadata-only changes (such as updating **From Name** or toggling **Enable email notifications**). Changing **SMTP Host**, **SMTP Port**, or **SMTP Username**, or weakening **Security** (for example, from `SSL/TLS` to `STARTTLS` or `None`), requires re-entering the password or checking **Clear saved password** so a stored credential is never forwarded to a different relay or sent over a weaker connection. Check **Clear saved password** to remove the saved password (for example, when switching to an unauthenticated relay).
- **From Address** and **From Name**: Sender email address (required when enabled) and optional display name.
- **`APP_BASE_URL` notice**: If the server does not have `APP_BASE_URL` configured, an informational alert notes that notification emails will omit direct ticket deep links until it is set.
- **Save Settings**: Validates and saves your changes immediately. When enabled, **SMTP Host**, **From Address**, and a password (if **SMTP Username** is set) are required.
- **Send Test Email**: Sends a fixed test email using the **saved** SMTP settings (unsaved form edits are ignored) exclusively to your own email address.

If environment variables (`SMTP_*`) are also configured on the server, they are re-applied on every server startup; see [Configuration reference](../operations/configuration.md#notification-email-smtp) for precedence details.

For details on event types, threading, retries, and user preferences, see [Notifications](./notifications.md#outbound-email-notifications).

## Sign-up CAPTCHA {#sign-up-captcha}

Open **Sign-up CAPTCHA** to protect the public [self-service sign-up](../getting-started/initial-setup.md#sign-up) form against automated abuse. CAPTCHA verification is **disabled by default** (`Disabled (None)`) and applies only to the initial sign-up request — sign-in and confirmation links are unaffected.

### Supported providers {#supported-captcha-providers}

Choose a provider in **CAPTCHA Provider**:

- **Disabled (None)**: No CAPTCHA widget is shown on the sign-up page.
- **Cloudflare Turnstile**: Renders a visible Turnstile challenge on `/signup`. Requires **Site Key** and **Secret Key**.
- **hCaptcha**: Renders a visible hCaptcha challenge on `/signup`. Requires **Site Key** and **Secret Key**.
- **Google Cloud reCAPTCHA Enterprise**: Requires **Site Key**, **Google Cloud Project ID**, and **Google Cloud API Key** (sent via the `x-goog-api-key` header, never in query parameters). Choose a **Verification Mode**:
  - **Checkbox (visible)**: Renders a visible reCAPTCHA Enterprise checkbox that visitors solve before submitting.
  - **Score (invisible)**: Runs invisibly when the visitor submits the form and rejects assessments scoring below **Minimum Score** (`0.0`–`1.0`, default `0.5`).

### Secret handling and fail-closed behavior {#captcha-secret-handling}

- **Write-only secrets**: Saved secret and API keys are encrypted at rest and never sent back to the browser. When a key is stored, the input displays a `Saved` placeholder; leave it blank to keep the existing key when updating metadata on the same provider.
- **Provider and project switches**: Enabling a different provider (including re-enabling after disabling) or changing **Google Cloud Project ID** while a secret key is saved requires entering a new secret or API key so a stored credential is never forwarded to a different provider or project.
- **Clear saved secret key**: Check this box (when disabling CAPTCHA) to remove the stored secret key.
- **Fail-closed verification**: When a provider is enabled, sign-up verifies the token before applying per-email throttling or sending confirmation emails. Missing or failed tokens are rejected, and provider errors, timeouts, or undecryptable keys reject sign-up rather than silently allowing requests through. For visible widgets, **Sign Up** stays disabled until solved and resets automatically after any submission error.

If `CAPTCHA_*` environment variables are configured on the server, they are re-applied on every server startup; see [Configuration reference](../operations/configuration.md#sign-up-captcha).
