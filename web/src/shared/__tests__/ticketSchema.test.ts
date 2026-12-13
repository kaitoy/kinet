import { describe, expect, it } from 'vitest';
import {
  DEFAULT_TICKET_SCHEMA,
  PRIORITY_TIER_GLYPHS,
  STATUS_SLOT_GLYPHS,
  buildDynamicDetailsDraft,
  buildDynamicDetailsPayload,
  formatDetailDisplayValue,
  formatPriorityLabel,
  formatStatusLabel,
  getAllStatusOptions,
  getDefaultPriority,
  getDetailFields,
  getInitialStatus,
  getPriorityOptions,
  getReopenTargetStatus,
  getStatusOptions,
  isClosedStatusFromSchema,
  isInitialStatusFromSchema,
  resolvePrioritySemanticTier,
  resolveStatusSemanticSlot,
} from '../ticketSchema';
import type { TicketFieldDefinition, TicketSchemaBundle } from '../types';

function makeCustomSchema(): TicketSchemaBundle {
  const customFields: TicketFieldDefinition[] = [
    ...DEFAULT_TICKET_SCHEMA.fields.map((field) => {
      if (field.storage_kind === 'priority') {
        return {
          ...field,
          default_value: 'p1',
          options: [
            {
              id: 'opt-p1',
              field_definition_id: field.id,
              option_key: 'p1',
              label: 'P1 Critical',
              description: null,
              display_order: 0,
              is_active: true,
              is_closed: false,
              is_initial: false,
              is_reopen_target: false,
            },
            {
              id: 'opt-p9',
              field_definition_id: field.id,
              option_key: 'legacy_p9',
              label: 'Legacy P9',
              description: null,
              display_order: 1,
              is_active: false,
              is_closed: false,
              is_initial: false,
              is_reopen_target: false,
            },
          ],
        };
      }
      if (field.storage_kind === 'status' && field.scope === 'incident') {
        return {
          ...field,
          options: [
            {
              id: 'st-intake',
              field_definition_id: field.id,
              option_key: 'intake',
              label: 'Intake',
              description: null,
              display_order: 0,
              is_active: true,
              is_closed: false,
              is_initial: true,
              is_reopen_target: false,
            },
            {
              id: 'st-reopen',
              field_definition_id: field.id,
              option_key: 'reworking',
              label: 'Reworking',
              description: null,
              display_order: 1,
              is_active: true,
              is_closed: false,
              is_initial: false,
              is_reopen_target: true,
            },
            {
              id: 'st-old-closed',
              field_definition_id: field.id,
              option_key: 'old_closed',
              label: 'Old Closed',
              description: null,
              display_order: 2,
              is_active: false,
              is_closed: true,
              is_initial: false,
              is_reopen_target: false,
            },
            {
              id: 'st-closed',
              field_definition_id: field.id,
              option_key: 'closed',
              label: 'Closed',
              description: null,
              display_order: 3,
              is_active: true,
              is_closed: true,
              is_initial: false,
              is_reopen_target: false,
            },
          ],
        };
      }
      return field;
    }),
    {
      id: 'fld-sla',
      field_key: 'sla_hours',
      label: 'SLA Hours',
      scope: 'global',
      field_kind: 'number',
      storage_kind: 'detail',
      is_system: false,
      is_required: false,
      default_value: 8,
      placeholder: '4',
      display_order: 1,
      requester_visible: true,
      is_active: true,
      options: [],
    },
    {
      id: 'fld-escalated',
      field_key: 'escalated',
      label: 'Escalated',
      scope: 'global',
      field_kind: 'boolean',
      storage_kind: 'detail',
      is_system: false,
      is_required: false,
      default_value: null,
      placeholder: null,
      display_order: 2,
      requester_visible: true,
      is_active: true,
      options: [],
    },
    {
      id: 'fld-tags',
      field_key: 'tags',
      label: 'Tags',
      scope: 'global',
      field_kind: 'multi_select',
      storage_kind: 'detail',
      is_system: false,
      is_required: false,
      default_value: null,
      placeholder: null,
      display_order: 3,
      requester_visible: true,
      is_active: true,
      options: [
        {
          id: 'opt-tag-a',
          field_definition_id: 'fld-tags',
          option_key: 'billing',
          label: 'Billing',
          description: null,
          display_order: 0,
          is_active: true,
          is_closed: false,
          is_initial: false,
          is_reopen_target: false,
        },
        {
          id: 'opt-tag-old',
          field_definition_id: 'fld-tags',
          option_key: 'legacy_tag',
          label: 'Legacy Tag',
          description: null,
          display_order: 1,
          is_active: false,
          is_closed: false,
          is_initial: false,
          is_reopen_target: false,
        },
      ],
    },
    {
      id: 'fld-req-code',
      field_key: 'cost_center',
      label: 'Cost Center',
      scope: 'incident',
      field_kind: 'text',
      storage_kind: 'detail',
      is_system: false,
      is_required: true,
      default_value: null,
      placeholder: 'CC-100',
      display_order: 10,
      requester_visible: false,
      is_active: true,
      options: [],
    },
    {
      id: 'fld-retired',
      field_key: 'retired_note',
      label: 'Retired Note',
      scope: 'incident',
      field_kind: 'text',
      storage_kind: 'detail',
      is_system: false,
      is_required: false,
      default_value: null,
      placeholder: null,
      display_order: 11,
      requester_visible: false,
      is_active: false,
      options: [],
    },
  ];
  return { fields: customFields };
}

describe('shared ticketSchema helpers', () => {
  it('seeds DEFAULT_TICKET_SCHEMA with all built-in priorities, statuses, and 24 detail fields', () => {
    expect(getPriorityOptions(DEFAULT_TICKET_SCHEMA).map((o) => o.option_key)).toEqual([
      'urgent',
      'high',
      'medium',
      'low',
    ]);
    expect(getDefaultPriority(DEFAULT_TICKET_SCHEMA)).toBe('medium');
    expect(getInitialStatus(DEFAULT_TICKET_SCHEMA, 'change_request')).toBe('draft');
    expect(getReopenTargetStatus(DEFAULT_TICKET_SCHEMA, 'problem')).toBe('investigating');
    expect(isClosedStatusFromSchema(DEFAULT_TICKET_SCHEMA, 'request', 'rejected')).toBe(true);
    expect(isClosedStatusFromSchema(DEFAULT_TICKET_SCHEMA, 'request', 'fulfilled')).toBe(false);
    expect(getAllStatusOptions(DEFAULT_TICKET_SCHEMA).length).toBeGreaterThan(10);

    const detailCount = DEFAULT_TICKET_SCHEMA.fields.filter((f) => f.storage_kind === 'detail').length;
    expect(detailCount).toBe(24);
    expect(
      getDetailFields(DEFAULT_TICKET_SCHEMA, 'inquiry', { requesterOnly: true }).map(
        (f) => f.field_key,
      ),
    ).toEqual(['category', 'channel']);
  });

  it('resolves dynamic priorities, statuses, labels, and inactive historical options', () => {
    const schema = makeCustomSchema();
    expect(getDefaultPriority(schema)).toBe('p1');
    expect(getPriorityOptions(schema).map((o) => o.option_key)).toEqual(['p1']);
    expect(
      getPriorityOptions(schema, { includeCurrentKey: 'legacy_p9' }).map((o) => o.option_key),
    ).toEqual(['p1', 'legacy_p9']);
    expect(formatPriorityLabel(schema, 'legacy_p9')).toBe('Legacy P9');

    expect(getInitialStatus(schema, 'incident')).toBe('intake');
    expect(isInitialStatusFromSchema(schema, 'incident', 'intake')).toBe(true);
    expect(getReopenTargetStatus(schema, 'incident')).toBe('reworking');
    expect(isClosedStatusFromSchema(schema, 'incident', 'old_closed')).toBe(true);
    expect(
      getStatusOptions(schema, 'incident', { includeCurrentKey: 'old_closed' }).map(
        (o) => o.option_key,
      ),
    ).toEqual(['intake', 'reworking', 'closed', 'old_closed']);
    expect(formatStatusLabel(schema, 'incident', 'old_closed')).toBe('Old Closed');
  });

  it('orders global fields before per-type fields and includes inactive fields only when present', () => {
    const schema = makeCustomSchema();
    const activeOnly = getDetailFields(schema, 'incident');
    expect(activeOnly.slice(0, 3).map((f) => f.field_key)).toEqual([
      'sla_hours',
      'escalated',
      'tags',
    ]);
    expect(activeOnly.some((f) => f.field_key === 'retired_note')).toBe(false);

    const withHistorical = getDetailFields(schema, 'incident', {
      existingDetails: { retired_note: 'old value' },
    });
    expect(withHistorical.some((f) => f.field_key === 'retired_note')).toBe(true);
  });

  it('builds drafts and validates all 7 field kinds including tri-state boolean and PATCH grandfathering', () => {
    const schema = makeCustomSchema();
    const fields = getDetailFields(schema, 'incident');

    // Create draft applies default_value (sla_hours=8), keeps unset boolean as ''
    const createDraft = buildDynamicDetailsDraft(fields, null, { applyDefaults: true });
    expect(createDraft.sla_hours).toBe('8');
    expect(createDraft.escalated).toBe('');
    expect(createDraft.tags).toEqual([]);

    // Missing required cost_center fails on create
    const missingReq = buildDynamicDetailsPayload(fields, createDraft, { mode: 'create' });
    expect(missingReq.error).toMatch(/cost center/i);

    // Valid create omits unset optional boolean (does NOT write false!), parses number & multi_select
    const validCreate = buildDynamicDetailsPayload(
      fields,
      {
        ...createDraft,
        cost_center: 'CC-200',
        sla_hours: '12.5',
        tags: ['billing'],
      },
      { mode: 'create' },
    );
    expect(validCreate.error).toBeNull();
    expect(validCreate.details).toEqual({
      sla_hours: 12.5,
      tags: ['billing'],
      cost_center: 'CC-200',
    });
    expect('escalated' in validCreate.details).toBe(false);

    // Explicit boolean 'false' writes boolean false
    const boolFalse = buildDynamicDetailsPayload(
      fields,
      { ...createDraft, cost_center: 'CC-200', escalated: 'false' },
      { mode: 'create' },
    );
    expect(boolFalse.error).toBeNull();
    expect(boolFalse.details.escalated).toBe(false);

    // Invalid number fails
    const badNum = buildDynamicDetailsPayload(
      fields,
      { ...createDraft, cost_center: 'CC-200', sla_hours: 'not-a-num' },
      { mode: 'create' },
    );
    expect(badNum.error).toMatch(/sla hours/i);

    // PATCH grandfathering: untouched missing required field does NOT block saving
    const existingLegacy = { tags: ['legacy_tag', 'billing'] };
    const patchDraft = buildDynamicDetailsDraft(fields, existingLegacy, { applyDefaults: false });
    const patchOk = buildDynamicDetailsPayload(
      fields,
      { ...patchDraft, escalated: 'true' },
      { mode: 'update', existingDetails: existingLegacy },
    );
    expect(patchOk.error).toBeNull();
    expect(patchOk.details.escalated).toBe(true);
    expect(patchOk.details.tags).toEqual(['legacy_tag', 'billing']);

    // Explicitly clearing an already-populated required field on PATCH fails
    const existingWithReq = { cost_center: 'CC-100' };
    const clearedReqDraft = buildDynamicDetailsDraft(fields, existingWithReq, {
      applyDefaults: false,
    });
    clearedReqDraft.cost_center = '';
    const clearedReqRes = buildDynamicDetailsPayload(fields, clearedReqDraft, {
      mode: 'update',
      existingDetails: existingWithReq,
    });
    expect(clearedReqRes.error).toMatch(/cost center/i);

    // Display formatting for boolean and multi_select
    const boolField = fields.find((f) => f.field_key === 'escalated')!;
    const tagsField = fields.find((f) => f.field_key === 'tags')!;
    expect(formatDetailDisplayValue(boolField, true)).toBe('Yes');
    expect(formatDetailDisplayValue(boolField, false)).toBe('No');
    expect(formatDetailDisplayValue(tagsField, ['billing', 'legacy_tag'])).toBe(
      'Billing, Legacy Tag',
    );
  });

  it('resolves lifecycle status semantic slots in strict DESIGN.md precedence order', () => {
    const customSchema = makeCustomSchema();

    // 1. Closed (seeded + custom + deleted historical closed)
    expect(resolveStatusSemanticSlot(DEFAULT_TICKET_SCHEMA, 'incident', 'closed')).toBe('closed');
    expect(resolveStatusSemanticSlot(DEFAULT_TICKET_SCHEMA, 'request', 'rejected')).toBe('closed');
    expect(resolveStatusSemanticSlot(DEFAULT_TICKET_SCHEMA, 'change_request', 'rolled_back')).toBe(
      'closed',
    );
    expect(resolveStatusSemanticSlot(customSchema, 'incident', 'old_closed')).toBe('closed');

    // 2. Initial (evaluated BEFORE is_reopen_target, so draft/planned resolve to initial)
    expect(resolveStatusSemanticSlot(DEFAULT_TICKET_SCHEMA, 'incident', 'new')).toBe('initial');
    expect(resolveStatusSemanticSlot(DEFAULT_TICKET_SCHEMA, 'change_request', 'draft')).toBe(
      'initial',
    );
    expect(resolveStatusSemanticSlot(DEFAULT_TICKET_SCHEMA, 'release', 'planned')).toBe('initial');
    expect(resolveStatusSemanticSlot(customSchema, 'incident', 'intake')).toBe('initial');

    // 3. Waiting
    expect(resolveStatusSemanticSlot(DEFAULT_TICKET_SCHEMA, 'inquiry', 'waiting_on_requester')).toBe(
      'waiting',
    );
    expect(resolveStatusSemanticSlot(DEFAULT_TICKET_SCHEMA, 'request', 'waiting_on_requester')).toBe(
      'waiting',
    );

    // 4. Resolved / completion statuses
    expect(resolveStatusSemanticSlot(DEFAULT_TICKET_SCHEMA, 'incident', 'mitigated')).toBe(
      'resolved',
    );
    expect(resolveStatusSemanticSlot(DEFAULT_TICKET_SCHEMA, 'incident', 'resolved')).toBe(
      'resolved',
    );
    expect(resolveStatusSemanticSlot(DEFAULT_TICKET_SCHEMA, 'change_request', 'completed')).toBe(
      'resolved',
    );
    expect(resolveStatusSemanticSlot(DEFAULT_TICKET_SCHEMA, 'inquiry', 'answered')).toBe(
      'resolved',
    );
    expect(resolveStatusSemanticSlot(DEFAULT_TICKET_SCHEMA, 'request', 'fulfilled')).toBe(
      'resolved',
    );
    expect(resolveStatusSemanticSlot(DEFAULT_TICKET_SCHEMA, 'release', 'deployed')).toBe(
      'resolved',
    );

    // 5. Active fallback (in-flight seeded + custom open + reopen target when not initial)
    expect(resolveStatusSemanticSlot(DEFAULT_TICKET_SCHEMA, 'incident', 'in_progress')).toBe(
      'active',
    );
    expect(resolveStatusSemanticSlot(DEFAULT_TICKET_SCHEMA, 'problem', 'investigating')).toBe(
      'active',
    );
    expect(resolveStatusSemanticSlot(customSchema, 'incident', 'reworking')).toBe('active');
    expect(resolveStatusSemanticSlot(customSchema, 'incident', 'brand_new_custom_state')).toBe(
      'active',
    );

    expect(STATUS_SLOT_GLYPHS.closed).toBe('⊘');
    expect(STATUS_SLOT_GLYPHS.initial).toBe('○');
    expect(STATUS_SLOT_GLYPHS.waiting).toBe('⏸\uFE0E');
    expect(STATUS_SLOT_GLYPHS.resolved).toBe('✓');
    expect(STATUS_SLOT_GLYPHS.active).toBe('◐');
  });

  it('resolves priority and severity semantic tiers with neutral fallback for custom options', () => {
    expect(resolvePrioritySemanticTier('urgent')).toBe('critical');
    expect(resolvePrioritySemanticTier('sev1')).toBe('critical');
    expect(resolvePrioritySemanticTier('emergency')).toBe('critical');

    expect(resolvePrioritySemanticTier('high')).toBe('high');
    expect(resolvePrioritySemanticTier('sev2')).toBe('high');

    expect(resolvePrioritySemanticTier('medium')).toBe('medium');
    expect(resolvePrioritySemanticTier('sev3')).toBe('medium');
    expect(resolvePrioritySemanticTier('normal')).toBe('medium');

    expect(resolvePrioritySemanticTier('low')).toBe('low');
    expect(resolvePrioritySemanticTier('sev4')).toBe('low');
    expect(resolvePrioritySemanticTier('standard')).toBe('low');

    expect(resolvePrioritySemanticTier('p1')).toBe('custom');
    expect(resolvePrioritySemanticTier('vip')).toBe('custom');

    expect(PRIORITY_TIER_GLYPHS).toEqual({
      critical: '◆',
      high: '▲',
      medium: '━',
      low: '▼',
      custom: '•',
    });
  });
});
