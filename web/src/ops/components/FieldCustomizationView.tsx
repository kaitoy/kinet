import { type FormEvent, useCallback, useEffect, useId, useMemo, useRef, useState } from 'react';
import { useDelayedPending } from '../../shared/DesignPrimitives';
import { ApiClientError, apiFetch } from '../../shared/api';
import {
  FIELD_KINDS,
  FIELD_KIND_LABELS,
  TICKET_TYPES,
  TICKET_TYPE_LABELS,
  type FieldKind,
  type FieldScope,
  type SchemaAuditLogRecord,
  type SchemaAuditLogsResponse,
  type TicketFieldDefinition,
  type TicketFieldOption,
  type TicketSchemaBundle,
} from '../../shared/types';
import { formatTimestamp } from '../ticketFieldMeta';

/** Props for {@link FieldCustomizationView}. */
export interface FieldCustomizationViewProps {
  /** Optional callback to return to the active ticket queue. */
  onBackToActive?: () => void;
}

const AUDIT_PAGE_SIZE = 50;

const SCOPES: readonly { value: FieldScope; label: string }[] = [
  { value: 'global', label: 'Global' },
  ...TICKET_TYPES.map((t) => ({ value: t as FieldScope, label: TICKET_TYPE_LABELS[t] })),
];

function supportsPlaceholder(field: Pick<TicketFieldDefinition, 'is_system' | 'field_kind'>): boolean {
  return (
    !field.is_system &&
    field.field_kind !== 'select' &&
    field.field_kind !== 'multi_select' &&
    field.field_kind !== 'boolean'
  );
}

function isAbortError(error: unknown): boolean {
  return error instanceof Error && error.name === 'AbortError';
}

function getErrorMessage(error: unknown, fallback: string): string {
  if (error instanceof ApiClientError && error.message) {
    return error.message;
  }
  if (error instanceof Error && error.message) {
    return error.message;
  }
  return fallback;
}

function parseDefaultValueInput(kind: FieldKind, raw: string): { value: unknown; error: string | null } {
  const trimmed = raw.trim();
  if (!trimmed) {
    return { value: null, error: null };
  }
  switch (kind) {
    case 'number': {
      const n = Number(trimmed);
      if (!Number.isFinite(n)) {
        return { value: null, error: 'Default value must be a valid number.' };
      }
      return { value: n, error: null };
    }
    case 'boolean':
      if (trimmed === 'true') return { value: true, error: null };
      if (trimmed === 'false') return { value: false, error: null };
      return { value: null, error: 'Default value for boolean must be true or false.' };
    case 'multi_select': {
      const items = trimmed
        .split(',')
        .map((s) => s.trim())
        .filter(Boolean);
      return { value: items.length > 0 ? Array.from(new Set(items)) : null, error: null };
    }
    default:
      return { value: trimmed, error: null };
  }
}

function formatDefaultValueInput(value: unknown): string {
  if (value === null || value === undefined) {
    return '';
  }
  if (Array.isArray(value)) {
    return value.join(', ');
  }
  return String(value);
}

/**
 * Admin-only view for managing customizable ticket field definitions, selectable options
 * (including per-type status workflows and priority lists), reordering, safe deactivation/deletion,
 * and schema audit history.
 */
export function FieldCustomizationView({ onBackToActive }: FieldCustomizationViewProps) {
  const idPrefix = useId();
  const schemaAbortRef = useRef<AbortController | null>(null);
  const auditAbortRef = useRef<AbortController | null>(null);
  const fieldsTabRef = useRef<HTMLButtonElement | null>(null);
  const auditTabRef = useRef<HTMLButtonElement | null>(null);

  const [activeTab, setActiveTab] = useState<'fields' | 'audit'>('fields');
  const [selectedScope, setSelectedScope] = useState<FieldScope>('global');
  const [fields, setFields] = useState<TicketFieldDefinition[]>([]);
  const [selectedFieldId, setSelectedFieldId] = useState<string | null>(null);

  const [loading, setLoading] = useState(true);
  const [errorMessage, setErrorMessage] = useState<string | null>(null);
  const [statusBanner, setStatusBanner] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  // Create Field form state
  const [createFieldOpen, setCreateFieldOpen] = useState(false);
  const [newFieldKey, setNewFieldKey] = useState('');
  const [newFieldLabel, setNewFieldLabel] = useState('');
  const [newFieldKind, setNewFieldKind] = useState<FieldKind>('text');
  const [newFieldRequired, setNewFieldRequired] = useState(false);
  const [newFieldRequesterVisible, setNewFieldRequesterVisible] = useState(false);
  const [newFieldPlaceholder, setNewFieldPlaceholder] = useState('');
  const [newFieldDefault, setNewFieldDefault] = useState('');
  const [newFieldOptionsText, setNewFieldOptionsText] = useState('');

  // Edit Field form state
  const [editingFieldId, setEditingFieldId] = useState<string | null>(null);
  const [editFieldLabel, setEditFieldLabel] = useState('');
  const [editFieldRequired, setEditFieldRequired] = useState(false);
  const [editFieldRequesterVisible, setEditFieldRequesterVisible] = useState(false);
  const [editFieldPlaceholder, setEditFieldPlaceholder] = useState('');
  const [editFieldDefault, setEditFieldDefault] = useState('');

  // Create Option form state
  const [createOptionOpen, setCreateOptionOpen] = useState(false);
  const [newOptKey, setNewOptKey] = useState('');
  const [newOptLabel, setNewOptLabel] = useState('');
  const [newOptDescription, setNewOptDescription] = useState('');
  const [newOptClosed, setNewOptClosed] = useState(false);
  const [newOptInitial, setNewOptInitial] = useState(false);
  const [newOptReopen, setNewOptReopen] = useState(false);

  // Edit Option form state
  const [editingOptionId, setEditingOptionId] = useState<string | null>(null);
  const [editOptLabel, setEditOptLabel] = useState('');
  const [editOptDescription, setEditOptDescription] = useState('');
  const [editOptClosed, setEditOptClosed] = useState(false);
  const [editOptInitial, setEditOptInitial] = useState(false);
  const [editOptReopen, setEditOptReopen] = useState(false);

  // Audit Log state
  const [auditItems, setAuditItems] = useState<SchemaAuditLogRecord[]>([]);
  const [auditTotal, setAuditTotal] = useState(0);
  const [auditOffset, setAuditOffset] = useState(0);
  const [auditLoading, setAuditLoading] = useState(false);
  const [auditError, setAuditError] = useState<string | null>(null);
  const showSchemaLoading = useDelayedPending(loading && fields.length === 0);
  const showAuditLoading = useDelayedPending(auditLoading && auditItems.length === 0);

  const loadSchema = useCallback(async () => {
    schemaAbortRef.current?.abort();
    const controller = new AbortController();
    schemaAbortRef.current = controller;

    setLoading(true);
    setErrorMessage(null);
    try {
      const data = await apiFetch<TicketSchemaBundle>('/api/v1/schema', {
        signal: controller.signal,
      });
      if (!controller.signal.aborted) {
        setFields(data.fields);
      }
    } catch (error) {
      if (!isAbortError(error) && !controller.signal.aborted) {
        setErrorMessage(getErrorMessage(error, 'Unable to load ticket field schema.'));
      }
    } finally {
      if (!controller.signal.aborted) {
        setLoading(false);
      }
    }
  }, []);

  const loadAuditLogs = useCallback(async (targetOffset = 0) => {
    auditAbortRef.current?.abort();
    const controller = new AbortController();
    auditAbortRef.current = controller;

    setAuditLoading(true);
    setAuditError(null);
    try {
      const data = await apiFetch<SchemaAuditLogsResponse>(
        `/api/v1/schema/audit-logs?limit=${AUDIT_PAGE_SIZE}&offset=${targetOffset}`,
        { signal: controller.signal },
      );
      if (!controller.signal.aborted) {
        setAuditItems(data.items);
        setAuditTotal(data.total);
        setAuditOffset(data.offset);
      }
    } catch (error) {
      if (!isAbortError(error) && !controller.signal.aborted) {
        setAuditError(getErrorMessage(error, 'Unable to load schema audit logs.'));
      }
    } finally {
      if (!controller.signal.aborted) {
        setAuditLoading(false);
      }
    }
  }, []);

  useEffect(() => {
    void loadSchema();
    return () => {
      schemaAbortRef.current?.abort();
      auditAbortRef.current?.abort();
    };
  }, [loadSchema]);

  useEffect(() => {
    if (activeTab === 'audit') {
      void loadAuditLogs(0);
    }
  }, [activeTab, loadAuditLogs]);

  const scopeFields = useMemo(() => {
    return fields
      .filter((f) => f.scope === selectedScope)
      .sort((a, b) => a.display_order - b.display_order || a.id.localeCompare(b.id));
  }, [fields, selectedScope]);

  const selectedField = useMemo(() => {
    const found = scopeFields.find((f) => f.id === selectedFieldId);
    if (found) {
      return found;
    }
    return (
      scopeFields.find((f) => f.field_kind === 'select' || f.field_kind === 'multi_select') ??
      scopeFields[0] ??
      null
    );
  }, [scopeFields, selectedFieldId]);

  const selectedFieldOptions = useMemo(() => {
    if (!selectedField) {
      return [];
    }
    return [...selectedField.options].sort(
      (a, b) => a.display_order - b.display_order || a.id.localeCompare(b.id),
    );
  }, [selectedField]);

  async function handleCreateField(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    setErrorMessage(null);
    setStatusBanner(null);

    const parsedDefault = parseDefaultValueInput(newFieldKind, newFieldDefault);
    if (parsedDefault.error) {
      setErrorMessage(parsedDefault.error);
      return;
    }

    const initialOptions =
      newFieldKind === 'select' || newFieldKind === 'multi_select'
        ? newFieldOptionsText
            .split('\n')
            .map((line) => line.trim())
            .filter(Boolean)
            .map((line) => {
              const [rawKey, rawLabel] = line.split(':').map((s) => s.trim());
              return {
                option_key: rawKey,
                label: rawLabel || rawKey,
              };
            })
        : [];

    setBusy(true);
    try {
      const created = await apiFetch<TicketFieldDefinition>('/api/v1/schema/fields', {
        method: 'POST',
        body: JSON.stringify({
          field_key: newFieldKey.trim(),
          label: newFieldLabel.trim(),
          scope: selectedScope,
          field_kind: newFieldKind,
          is_required: newFieldRequired,
          requester_visible: newFieldRequesterVisible,
          placeholder: newFieldPlaceholder.trim() || null,
          default_value: parsedDefault.value,
          options: initialOptions,
        }),
      });
      setCreateFieldOpen(false);
      setNewFieldKey('');
      setNewFieldLabel('');
      setNewFieldKind('text');
      setNewFieldRequired(false);
      setNewFieldRequesterVisible(false);
      setNewFieldPlaceholder('');
      setNewFieldDefault('');
      setNewFieldOptionsText('');
      setSelectedFieldId(created.id);
      setStatusBanner(`Created custom field "${created.label}".`);
      await loadSchema();
    } catch (error) {
      setErrorMessage(getErrorMessage(error, 'Failed to create field.'));
    } finally {
      setBusy(false);
    }
  }

  function startEditField(field: TicketFieldDefinition) {
    setEditingFieldId(field.id);
    setEditFieldLabel(field.label);
    setEditFieldRequired(field.is_required);
    setEditFieldRequesterVisible(field.requester_visible);
    setEditFieldPlaceholder(field.placeholder ?? '');
    setEditFieldDefault(formatDefaultValueInput(field.default_value));
    setErrorMessage(null);
  }

  async function handleSaveFieldEdit(event: FormEvent<HTMLFormElement>, field: TicketFieldDefinition) {
    event.preventDefault();
    setErrorMessage(null);
    setStatusBanner(null);

    const payload: Record<string, unknown> = {
      label: editFieldLabel.trim(),
    };

    if (!field.is_system) {
      payload.is_required = editFieldRequired;
      payload.requester_visible = editFieldRequesterVisible;
    }

    if (supportsPlaceholder(field)) {
      payload.placeholder = editFieldPlaceholder.trim();
    }

    if (field.storage_kind !== 'status') {
      const parsedDefault = parseDefaultValueInput(field.field_kind, editFieldDefault);
      if (parsedDefault.error) {
        setErrorMessage(parsedDefault.error);
        return;
      }
      payload.default_value = parsedDefault.value;
    }

    setBusy(true);
    try {
      await apiFetch<TicketFieldDefinition>(
        `/api/v1/schema/fields/${encodeURIComponent(field.id)}`,
        {
          method: 'PATCH',
          body: JSON.stringify(payload),
        },
      );
      setEditingFieldId(null);
      setStatusBanner(`Updated field "${editFieldLabel.trim()}".`);
      await loadSchema();
    } catch (error) {
      setErrorMessage(getErrorMessage(error, 'Failed to update field.'));
    } finally {
      setBusy(false);
    }
  }

  async function handleToggleFieldActive(field: TicketFieldDefinition) {
    setErrorMessage(null);
    setStatusBanner(null);
    setBusy(true);
    try {
      await apiFetch<TicketFieldDefinition>(
        `/api/v1/schema/fields/${encodeURIComponent(field.id)}`,
        {
          method: 'PATCH',
          body: JSON.stringify({ is_active: !field.is_active }),
        },
      );
      setStatusBanner(
        field.is_active
          ? `Deactivated field "${field.label}".`
          : `Reactivated field "${field.label}".`,
      );
      await loadSchema();
    } catch (error) {
      setErrorMessage(getErrorMessage(error, 'Failed to update field status.'));
    } finally {
      setBusy(false);
    }
  }

  async function handleDeleteField(field: TicketFieldDefinition) {
    setErrorMessage(null);
    setStatusBanner(null);
    setBusy(true);
    try {
      await apiFetch<void>(`/api/v1/schema/fields/${encodeURIComponent(field.id)}`, {
        method: 'DELETE',
      });
      if (selectedFieldId === field.id) {
        setSelectedFieldId(null);
      }
      setStatusBanner(`Deleted field "${field.label}".`);
      await loadSchema();
    } catch (error) {
      setErrorMessage(getErrorMessage(error, 'Failed to delete field.'));
    } finally {
      setBusy(false);
    }
  }

  async function handleReorderField(index: number, direction: -1 | 1) {
    const targetIndex = index + direction;
    if (targetIndex < 0 || targetIndex >= scopeFields.length) {
      return;
    }
    const reordered = [...scopeFields];
    const [moved] = reordered.splice(index, 1);
    reordered.splice(targetIndex, 0, moved);

    setErrorMessage(null);
    setBusy(true);
    try {
      const updated = await apiFetch<TicketSchemaBundle>('/api/v1/schema/fields/reorder', {
        method: 'POST',
        body: JSON.stringify({
          scope: selectedScope,
          field_ids: reordered.map((f) => f.id),
        }),
      });
      setFields(updated.fields);
    } catch (error) {
      setErrorMessage(getErrorMessage(error, 'Failed to reorder fields.'));
    } finally {
      setBusy(false);
    }
  }

  async function handleCreateOption(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    if (!selectedField) {
      return;
    }
    setErrorMessage(null);
    setStatusBanner(null);
    setBusy(true);
    try {
      const created = await apiFetch<TicketFieldOption>(
        `/api/v1/schema/fields/${encodeURIComponent(selectedField.id)}/options`,
        {
          method: 'POST',
          body: JSON.stringify({
            option_key: newOptKey.trim(),
            label: newOptLabel.trim(),
            description: newOptDescription.trim() || null,
            is_closed: selectedField.storage_kind === 'status' ? newOptClosed : false,
            is_initial: selectedField.storage_kind === 'status' ? newOptInitial : false,
            is_reopen_target: selectedField.storage_kind === 'status' ? newOptReopen : false,
          }),
        },
      );
      setCreateOptionOpen(false);
      setNewOptKey('');
      setNewOptLabel('');
      setNewOptDescription('');
      setNewOptClosed(false);
      setNewOptInitial(false);
      setNewOptReopen(false);
      setStatusBanner(`Added option "${created.label}".`);
      await loadSchema();
    } catch (error) {
      setErrorMessage(getErrorMessage(error, 'Failed to add option.'));
    } finally {
      setBusy(false);
    }
  }

  function startEditOption(opt: TicketFieldOption) {
    setEditingOptionId(opt.id);
    setEditOptLabel(opt.label);
    setEditOptDescription(opt.description ?? '');
    setEditOptClosed(opt.is_closed);
    setEditOptInitial(opt.is_initial);
    setEditOptReopen(opt.is_reopen_target);
    setErrorMessage(null);
  }

  async function handleSaveOptionEdit(event: FormEvent<HTMLFormElement>, opt: TicketFieldOption) {
    event.preventDefault();
    if (!selectedField) {
      return;
    }
    setErrorMessage(null);
    setStatusBanner(null);
    setBusy(true);
    try {
      const body: Record<string, unknown> = {
        label: editOptLabel.trim(),
        description: editOptDescription.trim(),
      };
      if (selectedField.storage_kind === 'status') {
        if (editOptClosed !== opt.is_closed) body.is_closed = editOptClosed;
        if (editOptInitial && !opt.is_initial) body.is_initial = true;
        if (editOptReopen && !opt.is_reopen_target) body.is_reopen_target = true;
      }
      await apiFetch<TicketFieldOption>(
        `/api/v1/schema/options/${encodeURIComponent(opt.id)}`,
        {
          method: 'PATCH',
          body: JSON.stringify(body),
        },
      );
      setEditingOptionId(null);
      setStatusBanner(`Updated option "${editOptLabel.trim()}".`);
      await loadSchema();
    } catch (error) {
      setErrorMessage(getErrorMessage(error, 'Failed to update option.'));
    } finally {
      setBusy(false);
    }
  }

  async function handleToggleOptionActive(opt: TicketFieldOption) {
    setErrorMessage(null);
    setStatusBanner(null);
    setBusy(true);
    try {
      await apiFetch<TicketFieldOption>(
        `/api/v1/schema/options/${encodeURIComponent(opt.id)}`,
        {
          method: 'PATCH',
          body: JSON.stringify({ is_active: !opt.is_active }),
        },
      );
      setStatusBanner(
        opt.is_active ? `Deactivated option "${opt.label}".` : `Reactivated option "${opt.label}".`,
      );
      await loadSchema();
    } catch (error) {
      setErrorMessage(getErrorMessage(error, 'Failed to update option status.'));
    } finally {
      setBusy(false);
    }
  }

  async function handleDeleteOption(opt: TicketFieldOption) {
    setErrorMessage(null);
    setStatusBanner(null);
    setBusy(true);
    try {
      await apiFetch<void>(`/api/v1/schema/options/${encodeURIComponent(opt.id)}`, {
        method: 'DELETE',
      });
      setStatusBanner(`Deleted option "${opt.label}".`);
      await loadSchema();
    } catch (error) {
      setErrorMessage(getErrorMessage(error, 'Failed to delete option.'));
    } finally {
      setBusy(false);
    }
  }

  async function handleReorderOption(index: number, direction: -1 | 1) {
    if (!selectedField) {
      return;
    }
    const targetIndex = index + direction;
    if (targetIndex < 0 || targetIndex >= selectedFieldOptions.length) {
      return;
    }
    const reordered = [...selectedFieldOptions];
    const [moved] = reordered.splice(index, 1);
    reordered.splice(targetIndex, 0, moved);

    setErrorMessage(null);
    setBusy(true);
    try {
      await apiFetch<TicketFieldDefinition>(
        `/api/v1/schema/fields/${encodeURIComponent(selectedField.id)}/options/reorder`,
        {
          method: 'POST',
          body: JSON.stringify({ option_ids: reordered.map((o) => o.id) }),
        },
      );
      await loadSchema();
    } catch (error) {
      setErrorMessage(getErrorMessage(error, 'Failed to reorder options.'));
    } finally {
      setBusy(false);
    }
  }

  const canManageOptions =
    selectedField !== null &&
    (selectedField.field_kind === 'select' || selectedField.field_kind === 'multi_select');

  return (
    <section className="ops-archive-view ops-schema-view" aria-label="Ticket fields and options">
      <div className="ops-archive-toolbar">
        <div className="ops-archive-heading-row">
          <h2>Ticket Fields &amp; Options</h2>
          {onBackToActive && (
            <button
              type="button"
              className="btn btn-secondary ops-btn-compact"
              onClick={onBackToActive}
            >
              Back to Active Queue
            </button>
          )}
        </div>

        <div role="tablist" aria-label="Schema management sections" className="ops-tablist">
          <button
            ref={fieldsTabRef}
            id={`${idPrefix}-tab-fields`}
            type="button"
            role="tab"
            aria-selected={activeTab === 'fields'}
            aria-controls={`${idPrefix}-panel-fields`}
            tabIndex={activeTab === 'fields' ? 0 : -1}
            className="ops-tab"
            onClick={() => setActiveTab('fields')}
            onKeyDown={(event) => {
              if (event.key === 'ArrowRight' || event.key === 'ArrowLeft' || event.key === 'End') {
                event.preventDefault();
                setActiveTab('audit');
                auditTabRef.current?.focus();
              } else if (event.key === 'Home') {
                event.preventDefault();
                fieldsTabRef.current?.focus();
              }
            }}
          >
            Fields &amp; Options
          </button>
          <button
            ref={auditTabRef}
            id={`${idPrefix}-tab-audit`}
            type="button"
            role="tab"
            aria-selected={activeTab === 'audit'}
            aria-controls={`${idPrefix}-panel-audit`}
            tabIndex={activeTab === 'audit' ? 0 : -1}
            className="ops-tab"
            onClick={() => setActiveTab('audit')}
            onKeyDown={(event) => {
              if (event.key === 'ArrowRight' || event.key === 'ArrowLeft' || event.key === 'Home') {
                event.preventDefault();
                setActiveTab('fields');
                fieldsTabRef.current?.focus();
              } else if (event.key === 'End') {
                event.preventDefault();
                auditTabRef.current?.focus();
              }
            }}
          >
            Audit Log
          </button>
        </div>
      </div>

      {statusBanner && (
        <div role="status" className="ops-status-banner">
          <span className="status-banner-message">
            <span className="badge-glyph" aria-hidden="true">
              ✓
            </span>
            <span>{statusBanner}</span>
          </span>
        </div>
      )}

      {errorMessage && (
        <div role="alert" className="form-alert">
          {errorMessage}
        </div>
      )}

      {activeTab === 'audit' ? (
        <div
          id={`${idPrefix}-panel-audit`}
          role="tabpanel"
          aria-labelledby={`${idPrefix}-tab-audit`}
          className="ops-schema-panel"
        >
          {auditError && (
            <div role="alert" className="form-alert">
              {auditError}
            </div>
          )}
          <div className="ops-list-summary">
            <span>
              {auditTotal === 0 || auditItems.length === 0
                ? 'Showing 0 of 0'
                : `Showing ${auditOffset + 1}–${auditOffset + auditItems.length} of ${auditTotal}`}
            </span>
            <div className="ops-inline-actions">
              <button
                type="button"
                className="btn btn-secondary ops-btn-compact"
                disabled={auditOffset === 0 || auditLoading}
                onClick={() => void loadAuditLogs(Math.max(0, auditOffset - AUDIT_PAGE_SIZE))}
              >
                Previous
              </button>
              <button
                type="button"
                className="btn btn-secondary ops-btn-compact"
                disabled={auditOffset + auditItems.length >= auditTotal || auditLoading}
                onClick={() => void loadAuditLogs(auditOffset + AUDIT_PAGE_SIZE)}
              >
                Next
              </button>
            </div>
          </div>
          {showAuditLoading ? (
            <p className="ops-muted">Loading schema audit history...</p>
          ) : !auditLoading && auditItems.length === 0 ? (
            <p className="ops-muted">No schema changes recorded yet.</p>
          ) : auditItems.length > 0 ? (
            <ul className="ops-schema-audit-list">
              {auditItems.map((entry) => (
                <li key={entry.id} className="ops-audit-item">
                  <div className="ops-comment-header">
                    <strong>{entry.action}</strong>
                    <span className="ops-mono-meta">
                      {entry.actor_display_name} · {formatTimestamp(entry.created_at)}
                    </span>
                  </div>
                  <div className="ops-mono-meta">
                    {entry.entity_type} ({entry.entity_id})
                  </div>
                  <pre className="ops-schema-diff-pre">{JSON.stringify(entry.diffs, null, 2)}</pre>
                </li>
              ))}
            </ul>
          ) : null}
        </div>
      ) : (
        <div
          id={`${idPrefix}-panel-fields`}
          role="tabpanel"
          aria-labelledby={`${idPrefix}-tab-fields`}
          className="ops-archive-view"
        >
          <div className="ops-schema-scopes" role="group" aria-label="Field scopes">
            {SCOPES.map((item) => (
              <button
                key={item.value}
                type="button"
                className={`btn ops-btn-compact ${
                  selectedScope === item.value ? 'btn-primary' : 'btn-secondary'
                }`}
                aria-pressed={selectedScope === item.value}
                onClick={() => {
                  setSelectedScope(item.value);
                  setSelectedFieldId(null);
                  setEditingFieldId(null);
                  setEditingOptionId(null);
                  setCreateOptionOpen(false);
                }}
              >
                {item.label}
              </button>
            ))}
          </div>

          {showSchemaLoading ? (
            <div className="ops-empty-state">
              <progress aria-label="Loading schema" />
              <p>Loading ticket fields...</p>
            </div>
          ) : !loading || fields.length > 0 ? (
            <div className="ops-schema-grid">
              <section className="ops-schema-panel" aria-label="Fields in scope">
                <div className="ops-archive-heading-row">
                  <h3>Fields ({scopeFields.length})</h3>
                  <button
                    type="button"
                    className="btn btn-primary ops-btn-compact"
                    onClick={() => setCreateFieldOpen((prev) => !prev)}
                  >
                    {createFieldOpen ? 'Cancel' : 'Add Custom Field'}
                  </button>
                </div>

                {createFieldOpen && (
                  <form onSubmit={handleCreateField} className="ops-schema-form">
                    <div className="ops-form-grid">
                      <div className="ops-field">
                        <label htmlFor={`${idPrefix}-new-key`} className="ops-field-label">
                          Field Key
                          <span className="ops-required-mark" aria-hidden="true">
                            {' '}
                            *
                          </span>
                        </label>
                        <input
                          id={`${idPrefix}-new-key`}
                          type="text"
                          className="ops-input ops-input-compact"
                          placeholder="e.g. customer_tier"
                          value={newFieldKey}
                          onChange={(e) => setNewFieldKey(e.target.value)}
                          required
                        />
                      </div>
                      <div className="ops-field">
                        <label htmlFor={`${idPrefix}-new-label`} className="ops-field-label">
                          Label
                          <span className="ops-required-mark" aria-hidden="true">
                            {' '}
                            *
                          </span>
                        </label>
                        <input
                          id={`${idPrefix}-new-label`}
                          type="text"
                          className="ops-input ops-input-compact"
                          placeholder="e.g. Customer Tier"
                          value={newFieldLabel}
                          onChange={(e) => setNewFieldLabel(e.target.value)}
                          required
                        />
                      </div>
                      <div className="ops-field">
                        <label htmlFor={`${idPrefix}-new-kind`} className="ops-field-label">
                          Field Type
                        </label>
                        <select
                          id={`${idPrefix}-new-kind`}
                          className="ops-input ops-input-compact"
                          value={newFieldKind}
                          onChange={(e) => setNewFieldKind(e.target.value as FieldKind)}
                        >
                          {FIELD_KINDS.map((kind) => (
                            <option key={kind} value={kind}>
                              {FIELD_KIND_LABELS[kind]}
                            </option>
                          ))}
                        </select>
                      </div>
                      <div className="ops-field">
                        <label htmlFor={`${idPrefix}-new-default`} className="ops-field-label">
                          Default Value
                        </label>
                        <input
                          id={`${idPrefix}-new-default`}
                          type="text"
                          className="ops-input ops-input-compact"
                          placeholder="Optional"
                          value={newFieldDefault}
                          onChange={(e) => setNewFieldDefault(e.target.value)}
                        />
                      </div>
                    </div>

                    <div className="ops-field">
                      <label htmlFor={`${idPrefix}-new-placeholder`} className="ops-field-label">
                        Placeholder
                      </label>
                      <input
                        id={`${idPrefix}-new-placeholder`}
                        type="text"
                        className="ops-input ops-input-compact"
                        value={newFieldPlaceholder}
                        onChange={(e) => setNewFieldPlaceholder(e.target.value)}
                      />
                    </div>

                    {(newFieldKind === 'select' || newFieldKind === 'multi_select') && (
                      <div className="ops-field">
                        <label htmlFor={`${idPrefix}-new-opts`} className="ops-field-label">
                          Initial Options (one per line: key: Label)
                        </label>
                        <textarea
                          id={`${idPrefix}-new-opts`}
                          className="ops-textarea"
                          rows={3}
                          placeholder={'gold: Gold\nsilver: Silver'}
                          value={newFieldOptionsText}
                          onChange={(e) => setNewFieldOptionsText(e.target.value)}
                        />
                      </div>
                    )}

                    <div className="ops-inline-actions">
                      <label className="ops-checkbox-row">
                        <input
                          type="checkbox"
                          checked={newFieldRequired}
                          onChange={(e) => setNewFieldRequired(e.target.checked)}
                        />
                        <span>Required</span>
                      </label>
                      <label className="ops-checkbox-row">
                        <input
                          type="checkbox"
                          checked={newFieldRequesterVisible}
                          onChange={(e) => setNewFieldRequesterVisible(e.target.checked)}
                        />
                        <span>Visible in Requester Portal</span>
                      </label>
                    </div>

                    <div>
                      <button
                        type="submit"
                        className="btn btn-primary ops-btn-compact"
                        disabled={busy}
                      >
                        Create Field
                      </button>
                    </div>
                  </form>
                )}

                <ul className="ops-schema-list">
                  {scopeFields.map((field, index) => {
                    const isSelected = selectedField?.id === field.id;
                    const isEditing = editingFieldId === field.id;
                    return (
                      <li
                        key={field.id}
                        className={`ops-schema-item${isSelected ? ' is-selected' : ''}`}
                      >
                        <div className="ops-schema-item-header">
                          <button
                            type="button"
                            className="btn-inline-toggle ops-schema-select-btn"
                            onClick={() => setSelectedFieldId(field.id)}
                          >
                            <strong>{field.label}</strong>
                          </button>
                          <div className="ops-schema-badges">
                            <code className="ops-muted">{field.field_key}</code>
                            <span className="ops-badge">{FIELD_KIND_LABELS[field.field_kind]}</span>
                            {field.is_system && <span className="ops-badge">System</span>}
                            {field.is_required && <span className="ops-badge">Required</span>}
                            {field.requester_visible && <span className="ops-badge">Portal</span>}
                            {!field.is_active && (
                              <span className="ops-badge ops-badge-archived">Inactive</span>
                            )}
                          </div>
                        </div>

                        <div className="ops-inline-actions">
                          <button
                            type="button"
                            className="btn btn-secondary ops-btn-compact"
                            disabled={busy || index === 0}
                            onClick={() => void handleReorderField(index, -1)}
                          >
                            Move Up
                          </button>
                          <button
                            type="button"
                            className="btn btn-secondary ops-btn-compact"
                            disabled={busy || index === scopeFields.length - 1}
                            onClick={() => void handleReorderField(index, 1)}
                          >
                            Move Down
                          </button>
                          <button
                            type="button"
                            className="btn btn-secondary ops-btn-compact"
                            disabled={busy}
                            onClick={() =>
                              isEditing ? setEditingFieldId(null) : startEditField(field)
                            }
                          >
                            {isEditing ? 'Cancel Edit' : 'Edit'}
                          </button>
                          {!field.is_system && (
                            <>
                              <button
                                type="button"
                                className="btn btn-secondary ops-btn-compact"
                                disabled={busy}
                                onClick={() => void handleToggleFieldActive(field)}
                              >
                                {field.is_active ? 'Deactivate' : 'Reactivate'}
                              </button>
                              <button
                                type="button"
                                className="btn btn-secondary ops-btn-compact ops-btn-danger-outline"
                                disabled={busy}
                                onClick={() => void handleDeleteField(field)}
                              >
                                Delete
                              </button>
                            </>
                          )}
                        </div>

                        {isEditing && (
                          <form
                            onSubmit={(e) => void handleSaveFieldEdit(e, field)}
                            className="ops-schema-form"
                          >
                            <div className="ops-form-grid">
                              <div className="ops-field">
                                <label
                                  htmlFor={`${idPrefix}-edit-label-${field.id}`}
                                  className="ops-field-label"
                                >
                                  Edit Label
                                  <span className="ops-required-mark" aria-hidden="true">
                                    {' '}
                                    *
                                  </span>
                                </label>
                                <input
                                  id={`${idPrefix}-edit-label-${field.id}`}
                                  type="text"
                                  className="ops-input ops-input-compact"
                                  value={editFieldLabel}
                                  onChange={(e) => setEditFieldLabel(e.target.value)}
                                  required
                                />
                              </div>
                              {field.storage_kind !== 'status' && (
                                <div className="ops-field">
                                  <label
                                    htmlFor={`${idPrefix}-edit-default-${field.id}`}
                                    className="ops-field-label"
                                  >
                                    Default Value
                                  </label>
                                  <input
                                    id={`${idPrefix}-edit-default-${field.id}`}
                                    type="text"
                                    className="ops-input ops-input-compact"
                                    value={editFieldDefault}
                                    onChange={(e) => setEditFieldDefault(e.target.value)}
                                  />
                                </div>
                              )}
                            </div>
                            {supportsPlaceholder(field) && (
                              <div className="ops-field">
                                <label
                                  htmlFor={`${idPrefix}-edit-ph-${field.id}`}
                                  className="ops-field-label"
                                >
                                  Placeholder
                                </label>
                                <input
                                  id={`${idPrefix}-edit-ph-${field.id}`}
                                  type="text"
                                  className="ops-input ops-input-compact"
                                  value={editFieldPlaceholder}
                                  onChange={(e) => setEditFieldPlaceholder(e.target.value)}
                                />
                              </div>
                            )}
                            {!field.is_system && (
                              <div className="ops-inline-actions">
                                <label className="ops-checkbox-row">
                                  <input
                                    type="checkbox"
                                    checked={editFieldRequired}
                                    onChange={(e) => setEditFieldRequired(e.target.checked)}
                                  />
                                  <span>Required</span>
                                </label>
                                <label className="ops-checkbox-row">
                                  <input
                                    type="checkbox"
                                    checked={editFieldRequesterVisible}
                                    onChange={(e) => setEditFieldRequesterVisible(e.target.checked)}
                                  />
                                  <span>Visible in Requester Portal</span>
                                </label>
                              </div>
                            )}
                            <button
                              type="submit"
                              className="btn btn-primary ops-btn-compact"
                              disabled={busy}
                            >
                              Save Field
                            </button>
                          </form>
                        )}
                      </li>
                    );
                  })}
                </ul>
              </section>

              <section className="ops-schema-panel" aria-label="Selectable options">
                <div className="ops-archive-heading-row">
                  <h3>
                    {selectedField
                      ? `Options for ${selectedField.label}`
                      : 'Selectable Options'}
                  </h3>
                  {canManageOptions && (
                    <button
                      type="button"
                      className="btn btn-primary ops-btn-compact"
                      onClick={() => setCreateOptionOpen((prev) => !prev)}
                    >
                      {createOptionOpen ? 'Cancel' : 'Add Option'}
                    </button>
                  )}
                </div>

                {!canManageOptions ? (
                  <p className="ops-muted">
                    Select a Single Select, Multi Select, Status, or Priority field to manage its
                    selectable options.
                  </p>
                ) : (
                  <>
                    {createOptionOpen && (
                      <form onSubmit={handleCreateOption} className="ops-schema-form">
                        <div className="ops-form-grid">
                          <div className="ops-field">
                            <label htmlFor={`${idPrefix}-opt-key`} className="ops-field-label">
                              Option Key
                              <span className="ops-required-mark" aria-hidden="true">
                                {' '}
                                *
                              </span>
                            </label>
                            <input
                              id={`${idPrefix}-opt-key`}
                              type="text"
                              className="ops-input ops-input-compact"
                              placeholder="e.g. p0_blocker"
                              value={newOptKey}
                              onChange={(e) => setNewOptKey(e.target.value)}
                              required
                            />
                          </div>
                          <div className="ops-field">
                            <label htmlFor={`${idPrefix}-opt-label`} className="ops-field-label">
                              Option Label
                              <span className="ops-required-mark" aria-hidden="true">
                                {' '}
                                *
                              </span>
                            </label>
                            <input
                              id={`${idPrefix}-opt-label`}
                              type="text"
                              className="ops-input ops-input-compact"
                              placeholder="e.g. P0 Blocker"
                              value={newOptLabel}
                              onChange={(e) => setNewOptLabel(e.target.value)}
                              required
                            />
                          </div>
                        </div>
                        <div className="ops-field">
                          <label htmlFor={`${idPrefix}-opt-desc`} className="ops-field-label">
                            Classification Description (Optional)
                          </label>
                          <input
                            id={`${idPrefix}-opt-desc`}
                            type="text"
                            className="ops-input ops-input-compact"
                            placeholder="Criteria used by AI triage suggestions"
                            value={newOptDescription}
                            onChange={(e) => setNewOptDescription(e.target.value)}
                          />
                        </div>
                        {selectedField.storage_kind === 'status' && (
                          <div className="ops-inline-actions">
                            <label className="ops-checkbox-row">
                              <input
                                type="checkbox"
                                checked={newOptClosed}
                                onChange={(e) => {
                                  setNewOptClosed(e.target.checked);
                                  if (e.target.checked) {
                                    setNewOptInitial(false);
                                    setNewOptReopen(false);
                                  }
                                }}
                              />
                              <span>Closed Status</span>
                            </label>
                            <label className="ops-checkbox-row">
                              <input
                                type="checkbox"
                                checked={newOptInitial}
                                disabled={newOptClosed}
                                onChange={(e) => setNewOptInitial(e.target.checked)}
                              />
                              <span>Initial Status</span>
                            </label>
                            <label className="ops-checkbox-row">
                              <input
                                type="checkbox"
                                checked={newOptReopen}
                                disabled={newOptClosed}
                                onChange={(e) => setNewOptReopen(e.target.checked)}
                              />
                              <span>Reopen Target</span>
                            </label>
                          </div>
                        )}
                        <div>
                          <button
                            type="submit"
                            className="btn btn-primary ops-btn-compact"
                            disabled={busy}
                          >
                            Save Option
                          </button>
                        </div>
                      </form>
                    )}

                    <ul className="ops-schema-list">
                      {selectedFieldOptions.map((opt, index) => {
                        const isEditing = editingOptionId === opt.id;
                        return (
                          <li key={opt.id} className="ops-schema-item">
                            <div className="ops-schema-item-header">
                              <strong>{opt.label}</strong>
                              <div className="ops-schema-badges">
                                <code className="ops-muted">{opt.option_key}</code>
                                {opt.is_initial && <span className="ops-badge">Initial</span>}
                                {opt.is_reopen_target && (
                                  <span className="ops-badge">Reopen Target</span>
                                )}
                                {opt.is_closed && <span className="ops-badge">Closed</span>}
                                {!opt.is_active && (
                                  <span className="ops-badge ops-badge-archived">Inactive</span>
                                )}
                              </div>
                            </div>
                            {opt.description && (
                              <p className="ops-muted">{opt.description}</p>
                            )}
                            <div className="ops-inline-actions">
                              <button
                                type="button"
                                className="btn btn-secondary ops-btn-compact"
                                disabled={busy || index === 0}
                                onClick={() => void handleReorderOption(index, -1)}
                              >
                                Move Up
                              </button>
                              <button
                                type="button"
                                className="btn btn-secondary ops-btn-compact"
                                disabled={busy || index === selectedFieldOptions.length - 1}
                                onClick={() => void handleReorderOption(index, 1)}
                              >
                                Move Down
                              </button>
                              <button
                                type="button"
                                className="btn btn-secondary ops-btn-compact"
                                disabled={busy}
                                onClick={() =>
                                  isEditing ? setEditingOptionId(null) : startEditOption(opt)
                                }
                              >
                                {isEditing ? 'Cancel Edit' : 'Edit'}
                              </button>
                              <button
                                type="button"
                                className="btn btn-secondary ops-btn-compact"
                                disabled={busy}
                                onClick={() => void handleToggleOptionActive(opt)}
                              >
                                {opt.is_active ? 'Deactivate' : 'Reactivate'}
                              </button>
                              <button
                                type="button"
                                className="btn btn-secondary ops-btn-compact ops-btn-danger-outline"
                                disabled={busy}
                                onClick={() => void handleDeleteOption(opt)}
                              >
                                Delete
                              </button>
                            </div>

                            {isEditing && (
                              <form
                                onSubmit={(e) => void handleSaveOptionEdit(e, opt)}
                                className="ops-schema-form"
                              >
                                <div className="ops-form-grid">
                                  <div className="ops-field">
                                    <label
                                      htmlFor={`${idPrefix}-edit-opt-label-${opt.id}`}
                                      className="ops-field-label"
                                    >
                                      Edit Option Label
                                      <span className="ops-required-mark" aria-hidden="true">
                                        {' '}
                                        *
                                      </span>
                                    </label>
                                    <input
                                      id={`${idPrefix}-edit-opt-label-${opt.id}`}
                                      type="text"
                                      className="ops-input ops-input-compact"
                                      value={editOptLabel}
                                      onChange={(e) => setEditOptLabel(e.target.value)}
                                      required
                                    />
                                  </div>
                                  <div className="ops-field">
                                    <label
                                      htmlFor={`${idPrefix}-edit-opt-desc-${opt.id}`}
                                      className="ops-field-label"
                                    >
                                      Description
                                    </label>
                                    <input
                                      id={`${idPrefix}-edit-opt-desc-${opt.id}`}
                                      type="text"
                                      className="ops-input ops-input-compact"
                                      value={editOptDescription}
                                      onChange={(e) => setEditOptDescription(e.target.value)}
                                    />
                                  </div>
                                </div>
                                {selectedField.storage_kind === 'status' && (
                                  <div className="ops-inline-actions">
                                    <label className="ops-checkbox-row">
                                      <input
                                        type="checkbox"
                                        checked={editOptClosed}
                                        disabled={opt.is_initial || opt.is_reopen_target}
                                        onChange={(e) => {
                                          const checked = e.target.checked;
                                          setEditOptClosed(checked);
                                          if (checked) {
                                            setEditOptInitial(false);
                                            setEditOptReopen(false);
                                          }
                                        }}
                                      />
                                      <span>Closed Status</span>
                                    </label>
                                    <label className="ops-checkbox-row">
                                      <input
                                        type="checkbox"
                                        checked={editOptInitial}
                                        disabled={editOptClosed || !opt.is_active || opt.is_initial}
                                        onChange={(e) => setEditOptInitial(e.target.checked)}
                                      />
                                      <span>Set as Initial</span>
                                    </label>
                                    <label className="ops-checkbox-row">
                                      <input
                                        type="checkbox"
                                        checked={editOptReopen}
                                        disabled={
                                          editOptClosed || !opt.is_active || opt.is_reopen_target
                                        }
                                        onChange={(e) => setEditOptReopen(e.target.checked)}
                                      />
                                      <span>Set as Reopen Target</span>
                                    </label>
                                  </div>
                                )}
                                <button
                                  type="submit"
                                  className="btn btn-primary ops-btn-compact"
                                  disabled={busy}
                                >
                                  Update Option
                                </button>
                              </form>
                            )}
                          </li>
                        );
                      })}
                    </ul>
                  </>
                )}
              </section>
            </div>
          ) : null}
        </div>
      )}
    </section>
  );
}
