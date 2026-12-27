const LAST_TENANT_STORAGE_KEY = 'kinet.lastTenant';

/** Name of the tenant last signed in to from this browser, or an empty string. */
export function readLastTenant(): string {
  try {
    return window.localStorage.getItem(LAST_TENANT_STORAGE_KEY) ?? '';
  } catch {
    return '';
  }
}

/** Prefill the sign-in page's tenant field with `tenant` from now on. */
export function rememberTenant(tenant: string): void {
  try {
    window.localStorage.setItem(LAST_TENANT_STORAGE_KEY, tenant);
  } catch {
    // Storage may be blocked; the user then types the name again next time.
  }
}
