import { ApiClientError, getErrorMessage } from '@/shared/api';

/** Message for a failed sign-up request: the server's own, except for a 403, which has none. */
export function signupErrorMessage(error: unknown): string {
  if (error instanceof ApiClientError && error.status === 403) {
    return 'Sign-up is not available right now.';
  }
  return getErrorMessage(error, 'Unable to sign up right now. Please try again.');
}
