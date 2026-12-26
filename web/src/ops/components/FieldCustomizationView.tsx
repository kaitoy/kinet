import {
  AlertTriangle,
  ArrowDown,
  ArrowUp,
  CheckCircle2,
  ChevronLeft,
  ChevronRight,
  Pencil,
  Plus,
  Power,
  RotateCcw,
  Trash2,
} from 'lucide-react';
import { type FormEvent, useCallback, useEffect, useId, useMemo, useRef, useState } from 'react';
import { Alert, AlertDescription } from '@/components/ui/alert';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Card, CardContent, CardHeader, CardTitle } from '@/components/ui/card';
import { Checkbox } from '@/components/ui/checkbox';
import { ColumnPicker } from '@/components/ui/column-picker';
import {
  DataTable,
  type DataTableColumnDef,
  type DataTableFilterValues,
  type DataTableSort,
} from '@/components/ui/data-table';
import { Input } from '@/components/ui/input';
import { Label } from '@/components/ui/label';
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@/components/ui/select';
import { Skeleton } from '@/components/ui/skeleton';
import { Tabs, TabsContent, TabsList, TabsTrigger } from '@/components/ui/tabs';
import { Textarea } from '@/components/ui/textarea';
import { useColumnVisibility } from '@/lib/useColumnVisibility';
import { cn } from '@/lib/utils';
import { WorkspaceViewHeader, useDelayedPending } from '@/shared/DesignPrimitives';
import { ApiClientError, apiFetch } from '@/shared/api';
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
} from '@/shared/types';
import { formatTimestamp } from '@/shared/formatTimestamp';
import { EditOnly } from '../readOnly';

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
  const [auditActionFilter, setAuditActionFilter] = useState('');
  const [auditEntityTypeFilter, setAuditEntityTypeFilter] = useState('');
  const [auditActorFilter, setAuditActorFilter] = useState('');
  const [auditSort, setAuditSort] = useState<DataTableSort | null>(null);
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

  const loadAuditLogs = useCallback(
    async (
      targetOffset = 0,
      overrides?: {
        action?: string;
        entityType?: string;
        actor?: string;
        sort?: DataTableSort | null;
      },
    ) => {
      auditAbortRef.current?.abort();
      const controller = new AbortController();
      auditAbortRef.current = controller;

      const effectiveAction = (overrides?.action ?? auditActionFilter).trim();
      const effectiveEntityType = (overrides?.entityType ?? auditEntityTypeFilter).trim();
      const effectiveActor = (overrides?.actor ?? auditActorFilter).trim();
      const effectiveSort =
        overrides && 'sort' in overrides ? (overrides.sort ?? null) : auditSort;

      setAuditLoading(true);
      setAuditError(null);
      try {
        const params = new URLSearchParams();
        if (effectiveAction) {
          params.set('action', effectiveAction);
        }
        if (effectiveEntityType) {
          params.set('entity_type', effectiveEntityType);
        }
        if (effectiveActor) {
          params.set('actor', effectiveActor);
        }
        if (effectiveSort) {
          params.set('sort_by', effectiveSort.field);
          params.set('sort_dir', effectiveSort.direction);
        }
        params.set('limit', String(AUDIT_PAGE_SIZE));
        params.set('offset', String(targetOffset));

        const data = await apiFetch<SchemaAuditLogsResponse>(
          `/api/v1/schema/audit-logs?${params.toString()}`,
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
    },
    [auditActionFilter, auditActorFilter, auditEntityTypeFilter, auditSort],
  );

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

  const auditColumns = useMemo<DataTableColumnDef<SchemaAuditLogRecord>[]>(
    () => [
      {
        id: 'action',
        header: 'Action',
        visibility: 'always',
        noTruncate: true,
        sortKey: 'action',
        filterKey: 'action',
        filter: { kind: 'text', placeholder: 'Filter action...' },
        className: 'align-top',
        cell: (entry) => (
          <Badge variant="outline" className="font-mono text-[0.71875rem]">
            {entry.action}
          </Badge>
        ),
      },
      {
        id: 'entity_type',
        header: 'Entity Type',
        visibility: 'default',
        noTruncate: true,
        sortKey: 'entity_type',
        filterKey: 'entity_type',
        filter: {
          kind: 'select',
          allLabel: 'All types',
          options: [
            { value: 'field_definition', label: 'Field Definition' },
            { value: 'field_option', label: 'Field Option' },
          ],
        },
        className: 'align-top font-mono text-xs text-foreground',
        cell: (entry) => entry.entity_type,
      },
      {
        id: 'entity_id',
        header: 'Entity ID',
        visibility: 'optional',
        className: 'align-top font-mono text-xs text-muted-foreground',
        cell: (entry) => entry.entity_id,
      },
      {
        id: 'actor',
        header: 'Actor',
        visibility: 'default',
        sortKey: 'actor',
        filterKey: 'actor',
        filter: { kind: 'text', placeholder: 'Filter actor...' },
        className: 'align-top font-medium text-foreground',
        cell: (entry) => entry.actor_display_name,
      },
      {
        id: 'created_at',
        header: 'Timestamp',
        visibility: 'default',
        noTruncate: true,
        sortKey: 'created_at',
        className: 'align-top',
        cell: (entry) => (
          <time
            dateTime={entry.created_at}
            title={formatTimestamp(entry.created_at)}
            className="font-mono text-xs text-muted-foreground tabular-nums"
          >
            {formatTimestamp(entry.created_at)}
          </time>
        ),
      },
      {
        id: 'diffs',
        header: 'Diffs',
        visibility: 'default',
        noTruncate: true,
        shrinkable: true,
        className: 'align-top whitespace-normal',
        cell: (entry) => (
          <pre className="m-0 max-w-xl overflow-x-auto rounded-[var(--radius-xs)] border border-border bg-[var(--color-ops-surface-recessed)] p-2 font-mono text-xs leading-relaxed text-foreground">
            {JSON.stringify(entry.diffs, null, 2)}
          </pre>
        ),
      },
    ],
    [],
  );

  const {
    visibleColumns: visibleAuditColumns,
    options: auditColumnOptions,
    selected: selectedAuditColumns,
    setSelected: setSelectedAuditColumns,
    reset: resetAuditColumns,
    customized: auditColumnsCustomized,
  } = useColumnVisibility('ops-schema-audit', auditColumns);

  const auditTableFilters = useMemo<DataTableFilterValues>(
    () => ({
      action: auditActionFilter,
      entity_type: auditEntityTypeFilter,
      actor: auditActorFilter,
    }),
    [auditActionFilter, auditActorFilter, auditEntityTypeFilter],
  );

  const handleAuditFilterChange = useCallback(
    (filterKey: string, value: string | string[] | undefined) => {
      const scalar = typeof value === 'string' ? value : '';
      switch (filterKey) {
        case 'action':
          setAuditActionFilter(scalar);
          break;
        case 'entity_type':
          setAuditEntityTypeFilter(scalar);
          break;
        case 'actor':
          setAuditActorFilter(scalar);
          break;
      }
    },
    [],
  );

  const hasAuditFiltersOrSort = Boolean(
    auditActionFilter.trim() || auditEntityTypeFilter || auditActorFilter.trim() || auditSort,
  );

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
    <section className="flex min-w-0 flex-col gap-3.5" aria-label="Ticket fields and options">
      <Tabs
        value={activeTab}
        onValueChange={(value) => setActiveTab(value as 'fields' | 'audit')}
        className="gap-3.5"
      >
        <Card className="gap-3 p-4">
          <WorkspaceViewHeader
            title="Ticket Fields & Options"
            onBack={onBackToActive}
            backLabel="Back to Active Queue"
          />

          <TabsList aria-label="Schema management sections">
            <TabsTrigger value="fields">Fields &amp; Options</TabsTrigger>
            <TabsTrigger value="audit">Schema Audit Log</TabsTrigger>
          </TabsList>
        </Card>

        {statusBanner && (
          <Alert
            role="status"
            aria-live="polite"
            className="items-center border-[var(--color-resolved-border)] bg-[var(--color-resolved-bg)] text-[var(--color-resolved-fg)] [&>svg]:text-[var(--color-resolved-fg)] *:data-[slot=alert-description]:text-[var(--color-resolved-fg)]"
          >
            <CheckCircle2 aria-hidden="true" focusable="false" />
            <AlertDescription>{statusBanner}</AlertDescription>
          </Alert>
        )}

        {errorMessage && (
          <Alert variant="destructive">
            <AlertTriangle aria-hidden="true" focusable="false" />
            <AlertDescription>{errorMessage}</AlertDescription>
          </Alert>
        )}

        <TabsContent value="fields" className="flex flex-col gap-3.5">
          <div className="flex flex-wrap gap-1.5" role="group" aria-label="Field scopes">
            {SCOPES.map((item) => {
              const selected = selectedScope === item.value;
              return (
                <Button
                  key={item.value}
                  type="button"
                  variant={selected ? 'default' : 'outline'}
                  size="sm"
                  aria-pressed={selected}
                  onClick={() => {
                    setSelectedScope(item.value);
                    setSelectedFieldId(null);
                    setEditingFieldId(null);
                    setEditingOptionId(null);
                    setCreateOptionOpen(false);
                  }}
                >
                  {item.label}
                </Button>
              );
            })}
          </div>

          {showSchemaLoading ? (
            <div
              role="status"
              aria-busy="true"
              aria-label="Loading ticket fields"
              className="space-y-3 py-2"
            >
              <span className="sr-only">Loading ticket fields...</span>
              <div
                aria-hidden="true"
                className="grid grid-cols-1 gap-4 xl:grid-cols-[minmax(22rem,1fr)_minmax(22rem,1fr)]"
              >
                <Skeleton className="h-64 w-full" />
                <Skeleton className="h-64 w-full" />
              </div>
            </div>
          ) : !loading || fields.length > 0 ? (
            <div className="grid grid-cols-1 items-start gap-4 xl:grid-cols-[minmax(22rem,1fr)_minmax(22rem,1fr)]">
              <Card className="gap-3 py-4" aria-label="Fields in scope">
                <CardHeader className="flex flex-row flex-wrap items-center justify-between gap-2 px-4 py-0">
                  <CardTitle>
                    <h3 className="text-[0.9375rem] font-semibold text-foreground">
                      Fields ({scopeFields.length})
                    </h3>
                  </CardTitle>
                  <EditOnly>
                    <Button
                      type="button"
                      size="compact"
                      onClick={() => setCreateFieldOpen((prev) => !prev)}
                    >
                      {createFieldOpen ? (
                        'Cancel'
                      ) : (
                        <>
                          <Plus className="size-3.5 shrink-0" aria-hidden="true" focusable="false" />
                          <span>Add Custom Field</span>
                        </>
                      )}
                    </Button>
                  </EditOnly>
                </CardHeader>

                <CardContent className="flex flex-col gap-3 px-4">
                  {createFieldOpen && (
                    <form
                      onSubmit={handleCreateField}
                      className="flex flex-col gap-3 rounded-[var(--radius-control)] border border-border bg-muted/40 p-3.5"
                    >
                      <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
                        <div className="flex min-w-0 flex-col gap-1">
                          <Label
                            htmlFor={`${idPrefix}-new-key`}
                            className="gap-1 text-[0.78125rem] font-semibold text-muted-foreground"
                          >
                            <span>Field Key</span>
                            <span className="text-[var(--color-critical-fg)]" aria-hidden="true">
                              *
                            </span>
                          </Label>
                          <Input
                            id={`${idPrefix}-new-key`}
                            type="text"
                            placeholder="e.g. customer_tier"
                            value={newFieldKey}
                            onChange={(e) => setNewFieldKey(e.target.value)}
                            required
                          />
                        </div>

                        <div className="flex min-w-0 flex-col gap-1">
                          <Label
                            htmlFor={`${idPrefix}-new-label`}
                            className="gap-1 text-[0.78125rem] font-semibold text-muted-foreground"
                          >
                            <span>Label</span>
                            <span className="text-[var(--color-critical-fg)]" aria-hidden="true">
                              *
                            </span>
                          </Label>
                          <Input
                            id={`${idPrefix}-new-label`}
                            type="text"
                            placeholder="e.g. Customer Tier"
                            value={newFieldLabel}
                            onChange={(e) => setNewFieldLabel(e.target.value)}
                            required
                          />
                        </div>

                        <div className="flex min-w-0 flex-col gap-1">
                          <Label
                            htmlFor={`${idPrefix}-new-kind`}
                            className="text-[0.78125rem] font-semibold text-muted-foreground"
                          >
                            Field Type
                          </Label>
                          <Select
                            value={newFieldKind}
                            onValueChange={(value) => setNewFieldKind(value as FieldKind)}
                          >
                            <SelectTrigger id={`${idPrefix}-new-kind`} className="w-full">
                              <SelectValue />
                            </SelectTrigger>
                            <SelectContent>
                              {FIELD_KINDS.map((kind) => (
                                <SelectItem key={kind} value={kind}>
                                  {FIELD_KIND_LABELS[kind]}
                                </SelectItem>
                              ))}
                            </SelectContent>
                          </Select>
                        </div>

                        <div className="flex min-w-0 flex-col gap-1">
                          <Label
                            htmlFor={`${idPrefix}-new-default`}
                            className="text-[0.78125rem] font-semibold text-muted-foreground"
                          >
                            Default Value
                          </Label>
                          <Input
                            id={`${idPrefix}-new-default`}
                            type="text"
                            placeholder="Optional"
                            value={newFieldDefault}
                            onChange={(e) => setNewFieldDefault(e.target.value)}
                          />
                        </div>
                      </div>

                      <div className="flex min-w-0 flex-col gap-1">
                        <Label
                          htmlFor={`${idPrefix}-new-placeholder`}
                          className="text-[0.78125rem] font-semibold text-muted-foreground"
                        >
                          Placeholder
                        </Label>
                        <Input
                          id={`${idPrefix}-new-placeholder`}
                          type="text"
                          value={newFieldPlaceholder}
                          onChange={(e) => setNewFieldPlaceholder(e.target.value)}
                        />
                      </div>

                      {(newFieldKind === 'select' || newFieldKind === 'multi_select') && (
                        <div className="flex min-w-0 flex-col gap-1">
                          <Label
                            htmlFor={`${idPrefix}-new-opts`}
                            className="text-[0.78125rem] font-semibold text-muted-foreground"
                          >
                            Initial Options (one per line: key: Label)
                          </Label>
                          <Textarea
                            id={`${idPrefix}-new-opts`}
                            className="min-h-[4.5rem]"
                            rows={3}
                            placeholder={'gold: Gold\nsilver: Silver'}
                            value={newFieldOptionsText}
                            onChange={(e) => setNewFieldOptionsText(e.target.value)}
                          />
                        </div>
                      )}

                      <div className="flex flex-wrap items-center gap-4">
                        <div className="flex items-center gap-2">
                          <Checkbox
                            id={`${idPrefix}-new-required`}
                            checked={newFieldRequired}
                            onCheckedChange={(checked) => setNewFieldRequired(checked === true)}
                          />
                          <Label
                            htmlFor={`${idPrefix}-new-required`}
                            className="cursor-pointer text-sm font-normal text-foreground"
                          >
                            Required
                          </Label>
                        </div>
                        <div className="flex items-center gap-2">
                          <Checkbox
                            id={`${idPrefix}-new-portal-visible`}
                            checked={newFieldRequesterVisible}
                            onCheckedChange={(checked) =>
                              setNewFieldRequesterVisible(checked === true)
                            }
                          />
                          <Label
                            htmlFor={`${idPrefix}-new-portal-visible`}
                            className="cursor-pointer text-sm font-normal text-foreground"
                          >
                            Visible in Requester Portal
                          </Label>
                        </div>
                      </div>

                      <div>
                        <Button type="submit" size="compact" disabled={busy}>
                          Create Field
                        </Button>
                      </div>
                    </form>
                  )}

                  <ul className="flex flex-col gap-2.5">
                    {scopeFields.map((field, index) => {
                      const isSelected = selectedField?.id === field.id;
                      const isEditing = editingFieldId === field.id;
                      return (
                        <li
                          key={field.id}
                          className={cn(
                            'flex flex-col gap-2.5 rounded-[var(--radius-control)] border p-3',
                            isSelected
                              ? 'border-[var(--color-accent-border)] border-s-[3px] border-s-primary bg-accent/40 forced-colors:border-s-[Highlight]'
                              : 'border-border bg-card',
                          )}
                        >
                          <div className="flex flex-wrap items-center justify-between gap-2">
                            <button
                              type="button"
                              aria-pressed={isSelected}
                              className="cursor-pointer border-0 bg-transparent p-0 text-start text-sm font-semibold text-foreground hover:text-primary focus-visible:outline-none focus-visible:ring-[length:var(--focus-ring-width)] focus-visible:ring-ring"
                              onClick={() => setSelectedFieldId(field.id)}
                            >
                              <strong>{field.label}</strong>
                            </button>
                            <div className="flex flex-wrap items-center gap-1.5">
                              <code className="rounded-[var(--radius-xs)] bg-muted px-1.5 py-0.5 font-mono text-xs text-muted-foreground">
                                {field.field_key}
                              </code>
                              <Badge variant="secondary" className="font-mono text-[0.6875rem]">
                                {FIELD_KIND_LABELS[field.field_kind]}
                              </Badge>
                              {field.is_system && (
                                <Badge
                                  variant="outline"
                                  className="border-[var(--color-info-border)] bg-[var(--color-info-bg)] font-mono text-[0.6875rem] text-[var(--color-info-fg)]"
                                >
                                  System
                                </Badge>
                              )}
                              {field.is_required && (
                                <Badge
                                  variant="outline"
                                  className="border-[var(--color-high-border)] bg-[var(--color-high-bg)] font-mono text-[0.6875rem] text-[var(--color-high-fg)]"
                                >
                                  Required
                                </Badge>
                              )}
                              {field.requester_visible && (
                                <Badge
                                  variant="outline"
                                  className="border-[var(--color-accent-border)] bg-[var(--color-accent-soft)] font-mono text-[0.6875rem] text-[var(--color-on-accent-soft)]"
                                >
                                  Portal
                                </Badge>
                              )}
                              {!field.is_active && (
                                <Badge
                                  variant="outline"
                                  className="border-[var(--color-waiting-border)] bg-[var(--color-waiting-bg)] font-mono text-[0.6875rem] text-[var(--color-waiting-fg)]"
                                >
                                  Inactive
                                </Badge>
                              )}
                            </div>
                          </div>

                          <EditOnly>
                            <div className="flex flex-wrap items-center gap-1.5">
                              <Button
                                type="button"
                                variant="outline"
                                size="compact"
                                disabled={busy || index === 0}
                                onClick={() => void handleReorderField(index, -1)}
                              >
                                <ArrowUp
                                  className="size-3.5 shrink-0"
                                  aria-hidden="true"
                                  focusable="false"
                                />
                                <span>Move Up</span>
                              </Button>
                              <Button
                                type="button"
                                variant="outline"
                                size="compact"
                                disabled={busy || index === scopeFields.length - 1}
                                onClick={() => void handleReorderField(index, 1)}
                              >
                                <ArrowDown
                                  className="size-3.5 shrink-0"
                                  aria-hidden="true"
                                  focusable="false"
                                />
                                <span>Move Down</span>
                              </Button>
                              <Button
                                type="button"
                                variant="outline"
                                size="compact"
                                disabled={busy}
                                onClick={() =>
                                  isEditing ? setEditingFieldId(null) : startEditField(field)
                                }
                              >
                                <Pencil
                                  className="size-3.5 shrink-0"
                                  aria-hidden="true"
                                  focusable="false"
                                />
                                <span>{isEditing ? 'Cancel Edit' : 'Edit'}</span>
                              </Button>
                              {!field.is_system && (
                                <>
                                  <Button
                                    type="button"
                                    variant="outline"
                                    size="compact"
                                    disabled={busy}
                                    onClick={() => void handleToggleFieldActive(field)}
                                  >
                                    <Power
                                      className="size-3.5 shrink-0"
                                      aria-hidden="true"
                                      focusable="false"
                                    />
                                    <span>{field.is_active ? 'Deactivate' : 'Reactivate'}</span>
                                  </Button>
                                  <Button
                                    type="button"
                                    variant="outline"
                                    size="compact"
                                    className="border-[var(--color-critical-border)] text-[var(--color-critical-fg)] hover:border-destructive hover:bg-[var(--color-critical-bg)]"
                                    disabled={busy}
                                    onClick={() => void handleDeleteField(field)}
                                  >
                                    <Trash2
                                      className="size-3.5 shrink-0"
                                      aria-hidden="true"
                                      focusable="false"
                                    />
                                    <span>Delete</span>
                                  </Button>
                                </>
                              )}
                            </div>
                          </EditOnly>

                          {isEditing && (
                            <form
                              onSubmit={(e) => void handleSaveFieldEdit(e, field)}
                              className="flex flex-col gap-3 border-t border-border pt-3"
                            >
                              <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
                                <div className="flex min-w-0 flex-col gap-1">
                                  <Label
                                    htmlFor={`${idPrefix}-edit-label-${field.id}`}
                                    className="gap-1 text-[0.78125rem] font-semibold text-muted-foreground"
                                  >
                                    <span>Edit Label</span>
                                    <span
                                      className="text-[var(--color-critical-fg)]"
                                      aria-hidden="true"
                                    >
                                      *
                                    </span>
                                  </Label>
                                  <Input
                                    id={`${idPrefix}-edit-label-${field.id}`}
                                    type="text"
                                    value={editFieldLabel}
                                    onChange={(e) => setEditFieldLabel(e.target.value)}
                                    required
                                  />
                                </div>
                                {field.storage_kind !== 'status' && (
                                  <div className="flex min-w-0 flex-col gap-1">
                                    <Label
                                      htmlFor={`${idPrefix}-edit-default-${field.id}`}
                                      className="text-[0.78125rem] font-semibold text-muted-foreground"
                                    >
                                      Default Value
                                    </Label>
                                    <Input
                                      id={`${idPrefix}-edit-default-${field.id}`}
                                      type="text"
                                      value={editFieldDefault}
                                      onChange={(e) => setEditFieldDefault(e.target.value)}
                                    />
                                  </div>
                                )}
                              </div>

                              {supportsPlaceholder(field) && (
                                <div className="flex min-w-0 flex-col gap-1">
                                  <Label
                                    htmlFor={`${idPrefix}-edit-ph-${field.id}`}
                                    className="text-[0.78125rem] font-semibold text-muted-foreground"
                                  >
                                    Placeholder
                                  </Label>
                                  <Input
                                    id={`${idPrefix}-edit-ph-${field.id}`}
                                    type="text"
                                    value={editFieldPlaceholder}
                                    onChange={(e) => setEditFieldPlaceholder(e.target.value)}
                                  />
                                </div>
                              )}

                              {!field.is_system && (
                                <div className="flex flex-wrap items-center gap-4">
                                  <div className="flex items-center gap-2">
                                    <Checkbox
                                      id={`${idPrefix}-edit-required-${field.id}`}
                                      checked={editFieldRequired}
                                      onCheckedChange={(checked) =>
                                        setEditFieldRequired(checked === true)
                                      }
                                    />
                                    <Label
                                      htmlFor={`${idPrefix}-edit-required-${field.id}`}
                                      className="cursor-pointer text-sm font-normal text-foreground"
                                    >
                                      Required
                                    </Label>
                                  </div>
                                  <div className="flex items-center gap-2">
                                    <Checkbox
                                      id={`${idPrefix}-edit-portal-${field.id}`}
                                      checked={editFieldRequesterVisible}
                                      onCheckedChange={(checked) =>
                                        setEditFieldRequesterVisible(checked === true)
                                      }
                                    />
                                    <Label
                                      htmlFor={`${idPrefix}-edit-portal-${field.id}`}
                                      className="cursor-pointer text-sm font-normal text-foreground"
                                    >
                                      Visible in Requester Portal
                                    </Label>
                                  </div>
                                </div>
                              )}

                              <div>
                                <Button type="submit" size="compact" disabled={busy}>
                                  Save Field
                                </Button>
                              </div>
                            </form>
                          )}
                        </li>
                      );
                    })}
                  </ul>
                </CardContent>
              </Card>

              <Card className="gap-3 py-4" aria-label="Selectable options">
                <CardHeader className="flex flex-row flex-wrap items-center justify-between gap-2 px-4 py-0">
                  <CardTitle>
                    <h3 className="text-[0.9375rem] font-semibold text-foreground">
                      {selectedField ? `Options for ${selectedField.label}` : 'Selectable Options'}
                    </h3>
                  </CardTitle>
                  {canManageOptions && (
                    <EditOnly>
                      <Button
                        type="button"
                        size="compact"
                        onClick={() => setCreateOptionOpen((prev) => !prev)}
                      >
                        {createOptionOpen ? (
                          'Cancel'
                        ) : (
                          <>
                            <Plus className="size-3.5 shrink-0" aria-hidden="true" focusable="false" />
                            <span>Add Option</span>
                          </>
                        )}
                      </Button>
                    </EditOnly>
                  )}
                </CardHeader>

                <CardContent className="flex flex-col gap-3 px-4">
                  {!canManageOptions ? (
                    <p className="text-[0.8125rem] text-muted-foreground">
                      Select a Single Select, Multi Select, Status, or Priority field to manage its
                      selectable options.
                    </p>
                  ) : (
                    <>
                      {createOptionOpen && (
                        <form
                          onSubmit={handleCreateOption}
                          className="flex flex-col gap-3 rounded-[var(--radius-control)] border border-border bg-muted/40 p-3.5"
                        >
                          <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
                            <div className="flex min-w-0 flex-col gap-1">
                              <Label
                                htmlFor={`${idPrefix}-opt-key`}
                                className="gap-1 text-[0.78125rem] font-semibold text-muted-foreground"
                              >
                                <span>Option Key</span>
                                <span className="text-[var(--color-critical-fg)]" aria-hidden="true">
                                  *
                                </span>
                              </Label>
                              <Input
                                id={`${idPrefix}-opt-key`}
                                type="text"
                                placeholder="e.g. p0_blocker"
                                value={newOptKey}
                                onChange={(e) => setNewOptKey(e.target.value)}
                                required
                              />
                            </div>
                            <div className="flex min-w-0 flex-col gap-1">
                              <Label
                                htmlFor={`${idPrefix}-opt-label`}
                                className="gap-1 text-[0.78125rem] font-semibold text-muted-foreground"
                              >
                                <span>Option Label</span>
                                <span className="text-[var(--color-critical-fg)]" aria-hidden="true">
                                  *
                                </span>
                              </Label>
                              <Input
                                id={`${idPrefix}-opt-label`}
                                type="text"
                                placeholder="e.g. P0 Blocker"
                                value={newOptLabel}
                                onChange={(e) => setNewOptLabel(e.target.value)}
                                required
                              />
                            </div>
                          </div>

                          <div className="flex min-w-0 flex-col gap-1">
                            <Label
                              htmlFor={`${idPrefix}-opt-desc`}
                              className="text-[0.78125rem] font-semibold text-muted-foreground"
                            >
                              Classification Description (Optional)
                            </Label>
                            <Input
                              id={`${idPrefix}-opt-desc`}
                              type="text"
                              placeholder="Criteria used by AI triage suggestions"
                              value={newOptDescription}
                              onChange={(e) => setNewOptDescription(e.target.value)}
                            />
                          </div>

                          {selectedField.storage_kind === 'status' && (
                            <div className="flex flex-wrap items-center gap-4">
                              <div className="flex items-center gap-2">
                                <Checkbox
                                  id={`${idPrefix}-opt-closed`}
                                  checked={newOptClosed}
                                  onCheckedChange={(checked) => {
                                    const isChecked = checked === true;
                                    setNewOptClosed(isChecked);
                                    if (isChecked) {
                                      setNewOptInitial(false);
                                      setNewOptReopen(false);
                                    }
                                  }}
                                />
                                <Label
                                  htmlFor={`${idPrefix}-opt-closed`}
                                  className="cursor-pointer text-sm font-normal text-foreground"
                                >
                                  Closed Status
                                </Label>
                              </div>
                              <div className="flex items-center gap-2">
                                <Checkbox
                                  id={`${idPrefix}-opt-initial`}
                                  checked={newOptInitial}
                                  disabled={newOptClosed}
                                  onCheckedChange={(checked) => setNewOptInitial(checked === true)}
                                />
                                <Label
                                  htmlFor={`${idPrefix}-opt-initial`}
                                  className="cursor-pointer text-sm font-normal text-foreground"
                                >
                                  Initial Status
                                </Label>
                              </div>
                              <div className="flex items-center gap-2">
                                <Checkbox
                                  id={`${idPrefix}-opt-reopen`}
                                  checked={newOptReopen}
                                  disabled={newOptClosed}
                                  onCheckedChange={(checked) => setNewOptReopen(checked === true)}
                                />
                                <Label
                                  htmlFor={`${idPrefix}-opt-reopen`}
                                  className="cursor-pointer text-sm font-normal text-foreground"
                                >
                                  Reopen Target
                                </Label>
                              </div>
                            </div>
                          )}

                          <div>
                            <Button type="submit" size="compact" disabled={busy}>
                              Save Option
                            </Button>
                          </div>
                        </form>
                      )}

                      <ul className="flex flex-col gap-2.5">
                        {selectedFieldOptions.map((opt, index) => {
                          const isEditing = editingOptionId === opt.id;
                          return (
                            <li
                              key={opt.id}
                              className="flex flex-col gap-2.5 rounded-[var(--radius-control)] border border-border bg-card p-3"
                            >
                              <div className="flex flex-wrap items-center justify-between gap-2">
                                <strong className="text-sm font-semibold text-foreground">
                                  {opt.label}
                                </strong>
                                <div className="flex flex-wrap items-center gap-1.5">
                                  <code className="rounded-[var(--radius-xs)] bg-muted px-1.5 py-0.5 font-mono text-xs text-muted-foreground">
                                    {opt.option_key}
                                  </code>
                                  {opt.is_initial && (
                                    <Badge
                                      variant="outline"
                                      className="border-[var(--color-info-border)] bg-[var(--color-info-bg)] font-mono text-[0.6875rem] text-[var(--color-info-fg)]"
                                    >
                                      Initial
                                    </Badge>
                                  )}
                                  {opt.is_reopen_target && (
                                    <Badge
                                      variant="outline"
                                      className="border-[var(--color-accent-border)] bg-[var(--color-accent-soft)] font-mono text-[0.6875rem] text-[var(--color-on-accent-soft)]"
                                    >
                                      Reopen Target
                                    </Badge>
                                  )}
                                  {opt.is_closed && (
                                    <Badge variant="secondary" className="font-mono text-[0.6875rem]">
                                      Closed
                                    </Badge>
                                  )}
                                  {!opt.is_active && (
                                    <Badge
                                      variant="outline"
                                      className="border-[var(--color-waiting-border)] bg-[var(--color-waiting-bg)] font-mono text-[0.6875rem] text-[var(--color-waiting-fg)]"
                                    >
                                      Inactive
                                    </Badge>
                                  )}
                                </div>
                              </div>

                              {opt.description && (
                                <p className="text-[0.8125rem] text-muted-foreground">
                                  {opt.description}
                                </p>
                              )}

                              <EditOnly>
                                <div className="flex flex-wrap items-center gap-1.5">
                                  <Button
                                    type="button"
                                    variant="outline"
                                    size="compact"
                                    disabled={busy || index === 0}
                                    onClick={() => void handleReorderOption(index, -1)}
                                  >
                                    <ArrowUp
                                      className="size-3.5 shrink-0"
                                      aria-hidden="true"
                                      focusable="false"
                                    />
                                    <span>Move Up</span>
                                  </Button>
                                  <Button
                                    type="button"
                                    variant="outline"
                                    size="compact"
                                    disabled={busy || index === selectedFieldOptions.length - 1}
                                    onClick={() => void handleReorderOption(index, 1)}
                                  >
                                    <ArrowDown
                                      className="size-3.5 shrink-0"
                                      aria-hidden="true"
                                      focusable="false"
                                    />
                                    <span>Move Down</span>
                                  </Button>
                                  <Button
                                    type="button"
                                    variant="outline"
                                    size="compact"
                                    disabled={busy}
                                    onClick={() =>
                                      isEditing ? setEditingOptionId(null) : startEditOption(opt)
                                    }
                                  >
                                    <Pencil
                                      className="size-3.5 shrink-0"
                                      aria-hidden="true"
                                      focusable="false"
                                    />
                                    <span>{isEditing ? 'Cancel Edit' : 'Edit'}</span>
                                  </Button>
                                  <Button
                                    type="button"
                                    variant="outline"
                                    size="compact"
                                    disabled={busy}
                                    onClick={() => void handleToggleOptionActive(opt)}
                                  >
                                    <Power
                                      className="size-3.5 shrink-0"
                                      aria-hidden="true"
                                      focusable="false"
                                    />
                                    <span>{opt.is_active ? 'Deactivate' : 'Reactivate'}</span>
                                  </Button>
                                  <Button
                                    type="button"
                                    variant="outline"
                                    size="compact"
                                    className="border-[var(--color-critical-border)] text-[var(--color-critical-fg)] hover:border-destructive hover:bg-[var(--color-critical-bg)]"
                                    disabled={busy}
                                    onClick={() => void handleDeleteOption(opt)}
                                  >
                                    <Trash2
                                      className="size-3.5 shrink-0"
                                      aria-hidden="true"
                                      focusable="false"
                                    />
                                    <span>Delete</span>
                                  </Button>
                                </div>
                              </EditOnly>

                              {isEditing && (
                                <form
                                  onSubmit={(e) => void handleSaveOptionEdit(e, opt)}
                                  className="flex flex-col gap-3 border-t border-border pt-3"
                                >
                                  <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
                                    <div className="flex min-w-0 flex-col gap-1">
                                      <Label
                                        htmlFor={`${idPrefix}-edit-opt-label-${opt.id}`}
                                        className="gap-1 text-[0.78125rem] font-semibold text-muted-foreground"
                                      >
                                        <span>Edit Option Label</span>
                                        <span
                                          className="text-[var(--color-critical-fg)]"
                                          aria-hidden="true"
                                        >
                                          *
                                        </span>
                                      </Label>
                                      <Input
                                        id={`${idPrefix}-edit-opt-label-${opt.id}`}
                                        type="text"
                                        value={editOptLabel}
                                        onChange={(e) => setEditOptLabel(e.target.value)}
                                        required
                                      />
                                    </div>
                                    <div className="flex min-w-0 flex-col gap-1">
                                      <Label
                                        htmlFor={`${idPrefix}-edit-opt-desc-${opt.id}`}
                                        className="text-[0.78125rem] font-semibold text-muted-foreground"
                                      >
                                        Description
                                      </Label>
                                      <Input
                                        id={`${idPrefix}-edit-opt-desc-${opt.id}`}
                                        type="text"
                                        value={editOptDescription}
                                        onChange={(e) => setEditOptDescription(e.target.value)}
                                      />
                                    </div>
                                  </div>

                                  {selectedField.storage_kind === 'status' && (
                                    <div className="flex flex-wrap items-center gap-4">
                                      <div className="flex items-center gap-2">
                                        <Checkbox
                                          id={`${idPrefix}-edit-opt-closed-${opt.id}`}
                                          checked={editOptClosed}
                                          disabled={opt.is_initial || opt.is_reopen_target}
                                          onCheckedChange={(checked) => {
                                            const isChecked = checked === true;
                                            setEditOptClosed(isChecked);
                                            if (isChecked) {
                                              setEditOptInitial(false);
                                              setEditOptReopen(false);
                                            }
                                          }}
                                        />
                                        <Label
                                          htmlFor={`${idPrefix}-edit-opt-closed-${opt.id}`}
                                          className="cursor-pointer text-sm font-normal text-foreground"
                                        >
                                          Closed Status
                                        </Label>
                                      </div>
                                      <div className="flex items-center gap-2">
                                        <Checkbox
                                          id={`${idPrefix}-edit-opt-initial-${opt.id}`}
                                          checked={editOptInitial}
                                          disabled={editOptClosed || !opt.is_active || opt.is_initial}
                                          onCheckedChange={(checked) =>
                                            setEditOptInitial(checked === true)
                                          }
                                        />
                                        <Label
                                          htmlFor={`${idPrefix}-edit-opt-initial-${opt.id}`}
                                          className="cursor-pointer text-sm font-normal text-foreground"
                                        >
                                          Set as Initial
                                        </Label>
                                      </div>
                                      <div className="flex items-center gap-2">
                                        <Checkbox
                                          id={`${idPrefix}-edit-opt-reopen-${opt.id}`}
                                          checked={editOptReopen}
                                          disabled={
                                            editOptClosed || !opt.is_active || opt.is_reopen_target
                                          }
                                          onCheckedChange={(checked) =>
                                            setEditOptReopen(checked === true)
                                          }
                                        />
                                        <Label
                                          htmlFor={`${idPrefix}-edit-opt-reopen-${opt.id}`}
                                          className="cursor-pointer text-sm font-normal text-foreground"
                                        >
                                          Set as Reopen Target
                                        </Label>
                                      </div>
                                    </div>
                                  )}

                                  <div>
                                    <Button type="submit" size="compact" disabled={busy}>
                                      Update Option
                                    </Button>
                                  </div>
                                </form>
                              )}
                            </li>
                          );
                        })}
                      </ul>
                    </>
                  )}
                </CardContent>
              </Card>
            </div>
          ) : null}
        </TabsContent>

        <TabsContent value="audit">
          <Card className="gap-0 overflow-hidden py-0">
            {auditError && (
              <div className="p-4 pb-0">
                <Alert variant="destructive">
                  <AlertTriangle aria-hidden="true" focusable="false" />
                  <AlertDescription>{auditError}</AlertDescription>
                </Alert>
              </div>
            )}

            <div className="flex flex-wrap items-center justify-between gap-2 border-b border-border bg-muted/40 px-4 py-2.5">
              <span className="font-mono text-xs font-medium text-muted-foreground tabular-nums">
                {auditTotal === 0 || auditItems.length === 0
                  ? 'Showing 0 of 0'
                  : `Showing ${auditOffset + 1}–${auditOffset + auditItems.length} of ${auditTotal}`}
              </span>
              <div className="inline-flex flex-wrap items-center gap-1.5">
                {hasAuditFiltersOrSort && (
                  <Button
                    type="button"
                    variant="outline"
                    size="compact"
                    disabled={auditLoading}
                    onClick={() => {
                      setAuditActionFilter('');
                      setAuditEntityTypeFilter('');
                      setAuditActorFilter('');
                      setAuditSort(null);
                    }}
                  >
                    <RotateCcw className="size-3.5 shrink-0" aria-hidden="true" focusable="false" />
                    <span>Reset</span>
                  </Button>
                )}
                <ColumnPicker
                  options={auditColumnOptions}
                  value={selectedAuditColumns}
                  onChange={setSelectedAuditColumns}
                  onReset={resetAuditColumns}
                  customized={auditColumnsCustomized}
                />
                <Button
                  type="button"
                  variant="outline"
                  size="compact"
                  disabled={auditOffset === 0 || auditLoading}
                  onClick={() => void loadAuditLogs(Math.max(0, auditOffset - AUDIT_PAGE_SIZE))}
                >
                  <ChevronLeft className="size-3.5 shrink-0" aria-hidden="true" focusable="false" />
                  <span>Previous</span>
                </Button>
                <Button
                  type="button"
                  variant="outline"
                  size="compact"
                  disabled={auditOffset + auditItems.length >= auditTotal || auditLoading}
                  onClick={() => void loadAuditLogs(auditOffset + AUDIT_PAGE_SIZE)}
                >
                  <span>Next</span>
                  <ChevronRight className="size-3.5 shrink-0" aria-hidden="true" focusable="false" />
                </Button>
              </div>
            </div>

            <DataTable
              columns={visibleAuditColumns}
              rows={auditItems}
              caption="Schema audit log entries"
              getRowKey={(entry) => entry.id}
              loading={showAuditLoading}
              loadingLabel="Loading schema audit history"
              emptyMessage="No schema changes recorded yet."
              sort={auditSort}
              onSortChange={setAuditSort}
              filters={auditTableFilters}
              onFilterChange={handleAuditFilterChange}
              containerClassName="max-h-[min(65dvh,42rem)]"
            />
          </Card>
        </TabsContent>
      </Tabs>
    </section>
  );
}
