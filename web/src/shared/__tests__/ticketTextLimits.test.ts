import { describe, expect, it } from 'vitest';
import {
  DEFAULT_TICKET_SCHEMA,
  buildDynamicDetailsPayload,
  getDetailFields,
} from '../ticketSchema';
import {
  MAX_COMMENT_BODY_CHARS,
  MAX_DETAILS_JSON_BYTES,
  MAX_DETAIL_TEXTAREA_CHARS,
  MAX_DETAIL_TEXT_CHARS,
  MAX_TICKET_DESCRIPTION_CHARS,
  MAX_TICKET_TITLE_CHARS,
  countUnicodeChars,
  getDetailFieldMaxChars,
  measureDetailsJsonBytes,
  mergeDetailsForSizeCheck,
  validateCommentBodyLength,
  validateDetailTextLength,
  validateDetailsJsonSize,
  validateTicketDescriptionLength,
  validateTicketTitleLength,
} from '../ticketTextLimits';
import type { TicketFieldDefinition } from '../types';

function makeTextareaField(key: string, label: string): TicketFieldDefinition {
  return {
    id: `fld-${key}`,
    field_key: key,
    label,
    scope: 'incident',
    field_kind: 'textarea',
    storage_kind: 'detail',
    is_system: false,
    is_required: false,
    default_value: null,
    placeholder: null,
    display_order: 10,
    requester_visible: false,
    is_active: true,
    options: [],
  };
}

describe('ticketTextLimits', () => {
  it('counts Unicode scalar values (code points) matching Rust str::chars().count()', () => {
    expect(countUnicodeChars('')).toBe(0);
    expect(countUnicodeChars('hello')).toBe(5);
    expect(countUnicodeChars('日本語')).toBe(3);
    // Emoji outside BMP uses 2 UTF-16 code units in JS (.length === 2), 1 Unicode scalar value.
    expect('🔥'.length).toBe(2);
    expect(countUnicodeChars('🔥')).toBe(1);
    expect(countUnicodeChars('🔥'.repeat(500))).toBe(500);
    // ZWJ family emoji has 7 Unicode scalar values (4 code points + 3 ZWJs).
    expect(countUnicodeChars('👨\u200d👩\u200d👧\u200d👦')).toBe(7);
  });

  it('returns detail max chars only for text and textarea field kinds', () => {
    expect(getDetailFieldMaxChars('text')).toBe(MAX_DETAIL_TEXT_CHARS);
    expect(getDetailFieldMaxChars('textarea')).toBe(MAX_DETAIL_TEXTAREA_CHARS);
    expect(getDetailFieldMaxChars('select')).toBeNull();
    expect(getDetailFieldMaxChars('multi_select')).toBeNull();
    expect(getDetailFieldMaxChars('number')).toBeNull();
    expect(getDetailFieldMaxChars('datetime')).toBeNull();
    expect(getDetailFieldMaxChars('boolean')).toBeNull();
  });

  it('enforces title boundary (500 trimmed Unicode chars)', () => {
    expect(validateTicketTitleLength('a'.repeat(MAX_TICKET_TITLE_CHARS))).toBeNull();
    expect(validateTicketTitleLength(`  ${'🔥'.repeat(MAX_TICKET_TITLE_CHARS)}  `)).toBeNull();

    const err = validateTicketTitleLength('🔥'.repeat(MAX_TICKET_TITLE_CHARS + 1));
    expect(err).toContain('500');
    expect(err).toContain('501');
  });

  it('enforces description boundary (50,000 raw Unicode chars without trimming)', () => {
    expect(validateTicketDescriptionLength('x'.repeat(MAX_TICKET_DESCRIPTION_CHARS))).toBeNull();
    expect(validateTicketDescriptionLength('🔥'.repeat(MAX_TICKET_DESCRIPTION_CHARS))).toBeNull();

    // Backend validates description without trimming surrounding whitespace.
    const trailingSpaceErr = validateTicketDescriptionLength(
      `${'x'.repeat(MAX_TICKET_DESCRIPTION_CHARS)} `,
    );
    expect(trailingSpaceErr).toContain('50,000');
    expect(trailingSpaceErr).toContain('50,001');
  });

  it('enforces comment body boundary (20,000 trimmed Unicode chars)', () => {
    expect(validateCommentBodyLength(`  ${'🔥'.repeat(MAX_COMMENT_BODY_CHARS)}  `)).toBeNull();

    const err = validateCommentBodyLength('🔥'.repeat(MAX_COMMENT_BODY_CHARS + 1));
    expect(err).toContain('20,000');
    expect(err).toContain('20,001');
  });

  it('enforces text (500) and textarea (4,000) detail field boundaries', () => {
    expect(
      validateDetailTextLength('Impact', 'text', '🔥'.repeat(MAX_DETAIL_TEXT_CHARS)),
    ).toBeNull();
    const textErr = validateDetailTextLength(
      'Impact',
      'text',
      '🔥'.repeat(MAX_DETAIL_TEXT_CHARS + 1),
    );
    expect(textErr).toContain('Impact');
    expect(textErr).toContain('500');
    expect(textErr).toContain('501');

    expect(
      validateDetailTextLength('Rollback Plan', 'textarea', '🔥'.repeat(MAX_DETAIL_TEXTAREA_CHARS)),
    ).toBeNull();
    const textareaErr = validateDetailTextLength(
      'Rollback Plan',
      'textarea',
      'a'.repeat(MAX_DETAIL_TEXTAREA_CHARS + 1),
    );
    expect(textareaErr).toContain('Rollback Plan');
    expect(textareaErr).toContain('4,000');
    expect(textareaErr).toContain('4,001');
  });

  it('measures UTF-8 JSON bytes accurately and enforces the 65,536-byte details boundary', () => {
    // '{"a":"..."}' has 8 ASCII overhead bytes; value length = 65536 - 8 = 65528 ASCII bytes.
    const exactValueLen = MAX_DETAILS_JSON_BYTES - '{"a":""}'.length;
    const exactDetails = { a: 'x'.repeat(exactValueLen), ignoredNull: null };
    expect(measureDetailsJsonBytes(exactDetails)).toBe(MAX_DETAILS_JSON_BYTES);
    expect(validateDetailsJsonSize(exactDetails)).toBeNull();

    const overByOne = { a: 'x'.repeat(exactValueLen + 1) };
    expect(measureDetailsJsonBytes(overByOne)).toBe(MAX_DETAILS_JSON_BYTES + 1);
    const err = validateDetailsJsonSize(overByOne);
    expect(err).toContain('65,536');
    expect(err).toContain('65,537');

    // Multi-byte UTF-8 characters (4 bytes per emoji) count by UTF-8 byte length, not chars.
    // 5 fields * 4,000 emoji chars = 20,000 chars = 80,000 UTF-8 bytes > 65,536 bytes.
    const multibyteDetails: Record<string, unknown> = {
      f1: '🔥'.repeat(4000),
      f2: '🔥'.repeat(4000),
      f3: '🔥'.repeat(4000),
      f4: '🔥'.repeat(4000),
      f5: '🔥'.repeat(4000),
    };
    expect(measureDetailsJsonBytes(multibyteDetails)).toBeGreaterThan(80_000);
    expect(validateDetailsJsonSize(multibyteDetails)).toContain('65,536');

    // mergeDetailsForSizeCheck drops null keys so clearing a large field reduces size.
    const shrunk = mergeDetailsForSizeCheck(multibyteDetails, { f4: null, f5: null });
    expect(measureDetailsJsonBytes(shrunk)).toBeLessThan(MAX_DETAILS_JSON_BYTES);
    expect(validateDetailsJsonSize(shrunk)).toBeNull();
  });

  it('enforces text, textarea, and merged details JSON limits inside buildDynamicDetailsPayload', () => {
    const incidentFields = getDetailFields(DEFAULT_TICKET_SCHEMA, 'incident');
    const changeFields = getDetailFields(DEFAULT_TICKET_SCHEMA, 'change_request');

    // Text detail limit on create
    const overTextCreate = buildDynamicDetailsPayload(
      incidentFields,
      { impact: 'a'.repeat(MAX_DETAIL_TEXT_CHARS + 1) },
      { mode: 'create' },
    );
    expect(overTextCreate.error).toContain('Impact');
    expect(overTextCreate.error).toContain('500');

    // Textarea detail limit on update (6,000-char stack trace scenario)
    const overTextareaUpdate = buildDynamicDetailsPayload(
      changeFields,
      { rollback_plan: 's'.repeat(6_000) },
      { mode: 'update', existingDetails: {} },
    );
    expect(overTextareaUpdate.error).toContain('Rollback Plan');
    expect(overTextareaUpdate.error).toContain('4,000');
    expect(overTextareaUpdate.error).toContain('6,000');

    // Untouched legacy over-limit detail field is grandfathered on update
    const legacyDetails = { impact: 'a'.repeat(MAX_DETAIL_TEXT_CHARS + 50) };
    const grandfatheredUpdate = buildDynamicDetailsPayload(
      incidentFields,
      { impact: legacyDetails.impact, affected_service: 'checkout-api' },
      { mode: 'update', existingDetails: legacyDetails },
    );
    expect(grandfatheredUpdate.error).toBeNull();

    // Total details JSON byte size limit on create across multiple valid textarea fields
    const multiFields = [1, 2, 3, 4, 5].map((n) => makeTextareaField(`note_${n}`, `Note ${n}`));
    const overTotalCreate = buildDynamicDetailsPayload(
      multiFields,
      {
        note_1: '🔥'.repeat(4000),
        note_2: '🔥'.repeat(4000),
        note_3: '🔥'.repeat(4000),
        note_4: '🔥'.repeat(4000),
        note_5: '🔥'.repeat(4000),
      },
      { mode: 'create' },
    );
    expect(overTotalCreate.error).toContain('65,536');

    // Single-field update (like inline editing) checks merged size including untouched existing fields
    const largeExisting: Record<string, unknown> = {
      note_1: '🔥'.repeat(4000),
      note_2: '🔥'.repeat(4000),
      note_3: '🔥'.repeat(4000),
      note_4: '🔥'.repeat(4000),
    };
    const impactField = incidentFields.find((f) => f.field_key === 'impact')!;
    const singleFieldOverTotal = buildDynamicDetailsPayload(
      [impactField],
      { impact: '🔥'.repeat(500) },
      { mode: 'update', existingDetails: largeExisting },
    );
    expect(singleFieldOverTotal.error).toContain('65,536');
  });
});
