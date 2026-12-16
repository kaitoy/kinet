import { clsx, type ClassValue } from 'clsx';
import { twMerge } from 'tailwind-merge';

/**
 * Merges conditional class values with Tailwind CSS conflict resolution so later
 * utility classes override earlier conflicting utilities deterministically.
 */
export function cn(...inputs: ClassValue[]): string {
  return twMerge(clsx(inputs));
}

/**
 * Non-empty sentinel value used by Radix `SelectItem` components because Radix
 * rejects empty string (`""`) item values. Translate at the UI boundary with
 * {@link toSelectValue} and {@link fromSelectValue}.
 */
export const SELECT_EMPTY_VALUE = '__empty__' as const;

/**
 * Converts a domain string value (where `""` represents unset / all) into a
 * non-empty Radix `Select` item value using {@link SELECT_EMPTY_VALUE}.
 */
export function toSelectValue(value: string): string {
  return value === '' ? SELECT_EMPTY_VALUE : value;
}

/**
 * Converts a Radix `Select` value back into the domain string value, restoring
 * {@link SELECT_EMPTY_VALUE} to `""`.
 */
export function fromSelectValue(value: string): string {
  return value === SELECT_EMPTY_VALUE ? '' : value;
}
