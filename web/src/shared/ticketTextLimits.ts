import type { FieldKind } from './types';

/** Maximum permitted length of a trimmed ticket title in Unicode scalar values. */
export const MAX_TICKET_TITLE_CHARS = 500;

/** Maximum permitted length of a ticket description in Unicode scalar values. */
export const MAX_TICKET_DESCRIPTION_CHARS = 50_000;

/** Maximum permitted length of a trimmed comment body in Unicode scalar values. */
export const MAX_COMMENT_BODY_CHARS = 20_000;

/** Maximum permitted length of an approval comment or override reason in Unicode scalar values. */
export const MAX_APPROVAL_COMMENT_CHARS = 2_000;

/** Maximum permitted length of a single-line custom `text` detail field value in Unicode scalar values. */
export const MAX_DETAIL_TEXT_CHARS = 500;

/** Maximum permitted length of a multi-line custom `textarea` detail field value in Unicode scalar values. */
export const MAX_DETAIL_TEXTAREA_CHARS = 4_000;

/** Maximum permitted serialized JSON byte size for a ticket's `details` object (64 KiB). */
export const MAX_DETAILS_JSON_BYTES = 65_536;

const utf8Encoder = new TextEncoder();

function formatCount(value: number): string {
  return value.toLocaleString('en-US');
}

/**
 * Count Unicode scalar values (code points) in `value`, matching Rust's `str::chars().count()`.
 * Surrogate pairs such as emoji count as a single character rather than two UTF-16 code units.
 */
export function countUnicodeChars(value: string): number {
  let count = 0;
  for (let i = 0; i < value.length; i += 1) {
    const code = value.charCodeAt(i);
    if (code >= 0xd800 && code <= 0xdbff && i + 1 < value.length) {
      const next = value.charCodeAt(i + 1);
      if (next >= 0xdc00 && next <= 0xdfff) {
        i += 1;
      }
    }
    count += 1;
  }
  return count;
}

/**
 * Return the maximum Unicode character limit for a custom detail field kind,
 * or `null` when the field kind is not a bounded text input.
 */
export function getDetailFieldMaxChars(fieldKind: FieldKind): number | null {
  switch (fieldKind) {
    case 'text':
      return MAX_DETAIL_TEXT_CHARS;
    case 'textarea':
      return MAX_DETAIL_TEXTAREA_CHARS;
    default:
      return null;
  }
}

/**
 * Validate that a trimmed ticket title does not exceed {@link MAX_TICKET_TITLE_CHARS}.
 * Returns a human-readable error message when over the limit, or `null` when valid.
 */
export function validateTicketTitleLength(title: string): string | null {
  const count = countUnicodeChars(title.trim());
  if (count > MAX_TICKET_TITLE_CHARS) {
    return `Title must be at most ${formatCount(MAX_TICKET_TITLE_CHARS)} characters (currently ${formatCount(count)}).`;
  }
  return null;
}

/**
 * Validate that a ticket description does not exceed {@link MAX_TICKET_DESCRIPTION_CHARS}.
 * Matches backend validation by counting the raw description without trimming.
 */
export function validateTicketDescriptionLength(description: string): string | null {
  const count = countUnicodeChars(description);
  if (count > MAX_TICKET_DESCRIPTION_CHARS) {
    return `Description must be at most ${formatCount(MAX_TICKET_DESCRIPTION_CHARS)} characters (currently ${formatCount(count)}).`;
  }
  return null;
}

/**
 * Validate that a trimmed comment body does not exceed {@link MAX_COMMENT_BODY_CHARS}.
 * Returns a human-readable error message when over the limit, or `null` when valid.
 */
export function validateCommentBodyLength(body: string): string | null {
  const count = countUnicodeChars(body.trim());
  if (count > MAX_COMMENT_BODY_CHARS) {
    return `Comment must be at most ${formatCount(MAX_COMMENT_BODY_CHARS)} characters (currently ${formatCount(count)}).`;
  }
  return null;
}

/**
 * Validate that a custom `text` or `textarea` detail field value does not exceed its
 * character limit ({@link MAX_DETAIL_TEXT_CHARS} or {@link MAX_DETAIL_TEXTAREA_CHARS}).
 */
export function validateDetailTextLength(
  fieldLabel: string,
  fieldKind: 'text' | 'textarea',
  value: string,
): string | null {
  const maxChars = fieldKind === 'text' ? MAX_DETAIL_TEXT_CHARS : MAX_DETAIL_TEXTAREA_CHARS;
  const count = countUnicodeChars(value);
  if (count > maxChars) {
    return `${fieldLabel} must be at most ${formatCount(maxChars)} characters (currently ${formatCount(count)}).`;
  }
  return null;
}

/**
 * Merge an existing `details` object with a patch object, removing keys whose resulting
 * value is `null` or `undefined` to mirror server-side `details` merge semantics.
 */
export function mergeDetailsForSizeCheck(
  existing: Record<string, unknown> | null | undefined,
  patch: Record<string, unknown>,
): Record<string, unknown> {
  const merged: Record<string, unknown> = {};
  if (existing) {
    for (const [key, value] of Object.entries(existing)) {
      if (value !== null && value !== undefined) {
        merged[key] = value;
      }
    }
  }
  for (const [key, value] of Object.entries(patch)) {
    if (value === null || value === undefined) {
      delete merged[key];
    } else {
      merged[key] = value;
    }
  }
  return merged;
}

/**
 * Measure the UTF-8 byte length of a `details` object's compact JSON serialization
 * after omitting `null` / `undefined` keys, matching backend `serde_json::to_vec` size checks.
 */
export function measureDetailsJsonBytes(details: Record<string, unknown>): number {
  const cleaned: Record<string, unknown> = {};
  for (const [key, value] of Object.entries(details)) {
    if (value !== null && value !== undefined) {
      cleaned[key] = value;
    }
  }
  return utf8Encoder.encode(JSON.stringify(cleaned)).length;
}

/**
 * Validate that a serialized `details` JSON object does not exceed {@link MAX_DETAILS_JSON_BYTES}.
 * Returns a human-readable error message when over the limit, or `null` when valid.
 */
export function validateDetailsJsonSize(details: Record<string, unknown>): string | null {
  const bytes = measureDetailsJsonBytes(details);
  if (bytes > MAX_DETAILS_JSON_BYTES) {
    return `Details must be at most ${formatCount(MAX_DETAILS_JSON_BYTES)} bytes in total (currently ${formatCount(bytes)} bytes).`;
  }
  return null;
}
