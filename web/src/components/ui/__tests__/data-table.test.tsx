import { act, cleanup, fireEvent, render, screen, within } from '@testing-library/react';
import { useState } from 'react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { useColumnVisibility } from '@/lib/useColumnVisibility';
import { ColumnPicker } from '../column-picker';
import {
  BOOL_FILTER_OPTIONS,
  DataTable,
  boolCell,
  fitColumnWidths,
  type DataTableColumnDef,
  type DataTableFilterValues,
  type DataTableSort,
} from '../data-table';
import { TooltipProvider } from '../tooltip';
import { TruncatedCell } from '../truncated-cell';

interface SampleRow {
  id: string;
  key: string;
  title: string;
  status: string;
  tags: string[];
  active: boolean;
}

const SAMPLE_ROWS: SampleRow[] = [
  {
    id: 'row-1',
    key: 'INC-1',
    title: 'Checkout API latency spike',
    status: 'open',
    tags: ['payments', 'edge'],
    active: true,
  },
  {
    id: 'row-2',
    key: 'INC-2',
    title: 'VPN certificate renewal',
    status: 'closed',
    tags: ['infra'],
    active: false,
  },
];

describe('fitColumnWidths', () => {
  const cols: DataTableColumnDef<SampleRow>[] = [
    { id: 'key', header: 'Key', cell: (r) => r.key, noTruncate: true },
    { id: 'title', header: 'Title', cell: (r) => r.title },
    { id: 'status', header: 'Status', cell: (r) => r.status },
    { id: 'actions', header: 'Actions', cell: () => null, noTruncate: true },
  ];

  it('leaves natural widths untouched when total fits available width', () => {
    const natural = { key: 90, title: 260, status: 120, actions: 150 };
    const fitted = fitColumnWidths(cols, natural, 800, {
      key: 80,
      title: 90,
      status: 100,
      actions: 100,
    });
    expect(fitted).toEqual(natural);
  });

  it('caps only the widest flexible columns via water-filling while protecting headerMin and noTruncate', () => {
    const natural = { key: 100, title: 600, status: 130, actions: 160 };
    const headerMin = { key: 80, title: 90, status: 100, actions: 100 };
    // Total = 990, available = 600. Fixed (key + actions) = 260 -> budget for flexible = 340.
    // Status (130) is below 340/2=170, so status keeps 130 and title takes remaining 210.
    const fitted = fitColumnWidths(cols, natural, 600, headerMin);
    expect(fitted.key).toBe(100);
    expect(fitted.actions).toBe(160);
    expect(fitted.status).toBe(130);
    expect(fitted.title).toBe(210);
  });

  it('never shrinks a column below its headerMin floor even on narrow containers', () => {
    const natural = { key: 100, title: 300, status: 120, actions: 160 };
    const headerMin = { key: 90, title: 110, status: 105, actions: 120 };
    const fitted = fitColumnWidths(cols, natural, 250, headerMin);
    expect(fitted.title).toBeGreaterThanOrEqual(110);
    expect(fitted.status).toBeGreaterThanOrEqual(105);
  });
});

describe('boolCell & BOOL_FILTER_OPTIONS', () => {
  it('renders checkmark for true and em dash for false/nullish', () => {
    expect(boolCell(true)).toBe('✓');
    expect(boolCell(false)).toBe('—');
    expect(boolCell(null)).toBe('—');
    expect(boolCell(undefined)).toBe('—');
    expect(BOOL_FILTER_OPTIONS).toEqual([
      { label: 'Yes', value: 'true' },
      { label: 'No', value: 'false' },
    ]);
  });
});

describe('DataTable, TableHeaderMenu, and ColumnPicker', () => {
  beforeEach(() => {
    window.localStorage.clear();
  });

  afterEach(() => {
    cleanup();
    vi.useRealTimers();
    window.localStorage.clear();
  });

  function InteractiveTableHarness({
    virtualize = false,
    onRowClick,
  }: {
    virtualize?: boolean;
    onRowClick?: (row: SampleRow) => void;
  }) {
    const [sort, setSort] = useState<DataTableSort | null>(null);
    const [filters, setFilters] = useState<DataTableFilterValues>({});
    const [selectedId, setSelectedId] = useState<string | null>(SAMPLE_ROWS[0].id);

    const allColumns: DataTableColumnDef<SampleRow>[] = [
      {
        id: 'key',
        header: 'Key',
        visibility: 'always',
        noTruncate: true,
        sortKey: 'key',
        filterKey: 'key',
        filter: { kind: 'text', placeholder: 'Filter key...' },
        cell: (r) => r.key,
      },
      {
        id: 'title',
        header: 'Title',
        visibility: 'default',
        sortKey: 'title',
        filterKey: 'title',
        filter: { kind: 'text', placeholder: 'Filter title...' },
        cell: (r) => r.title,
      },
      {
        id: 'status',
        header: 'Status',
        visibility: 'default',
        sortKey: 'status',
        filterKey: 'status',
        filter: {
          kind: 'select',
          allLabel: 'All statuses',
          options: [
            { value: 'open', label: 'Open' },
            { value: 'closed', label: 'Closed' },
          ],
        },
        cell: (r) => r.status,
      },
      {
        id: 'tags',
        header: 'Tags',
        visibility: 'optional',
        filterKey: 'tags',
        filter: {
          kind: 'multi_select',
          options: [
            { value: 'payments', label: 'Payments' },
            { value: 'edge', label: 'Edge' },
            { value: 'infra', label: 'Infra' },
          ],
        },
        cell: (r) => r.tags.join(', '),
      },
      {
        id: 'active',
        header: 'Active',
        visibility: 'optional',
        sortKey: 'active',
        filterKey: 'active',
        filter: {
          kind: 'select',
          allLabel: 'All',
          options: BOOL_FILTER_OPTIONS,
        },
        cell: (r) => boolCell(r.active),
      },
    ];

    const visibility = useColumnVisibility('test-table', allColumns);

    return (
      <div>
        <ColumnPicker
          options={visibility.options}
          value={visibility.selected}
          onChange={visibility.setSelected}
          onReset={visibility.reset}
          customized={visibility.customized}
        />
        <DataTable
          columns={visibility.visibleColumns}
          rows={SAMPLE_ROWS}
          caption="Sample records"
          getRowKey={(r) => r.id}
          sort={sort}
          onSortChange={setSort}
          filters={filters}
          onFilterChange={(key, value) =>
            setFilters((prev) => ({ ...prev, [key]: value }))
          }
          selectedRowKey={selectedId}
          onRowClick={(row) => {
            setSelectedId(row.id);
            onRowClick?.(row);
          }}
          virtualize={virtualize}
        />
        <output data-testid="state-dump">
          {JSON.stringify({ sort, filters, visible: visibility.visibleColumns.map((c) => c.id) })}
        </output>
      </div>
    );
  }

  it('sets aria-sort only on the active <th>, updates single indicator states, and supports sort toggle/clear', () => {
    render(<InteractiveTableHarness />);

    const table = screen.getByRole('table', { name: 'Sample records' });
    expect(table).toBeTruthy();
    const region = screen.getByRole('region', { name: 'Sample records' });
    expect(region.getAttribute('tabindex')).toBe('0');

    const titleHeaderBtn = screen.getByTestId('data-table-header-title');
    const titleTh = titleHeaderBtn.closest('th')!;
    const keyTh = screen.getByTestId('data-table-header-key').closest('th')!;

    expect(titleTh.getAttribute('aria-sort')).toBeNull();
    expect(titleHeaderBtn.getAttribute('aria-sort')).toBeNull();
    expect(titleHeaderBtn.querySelector('[data-header-indicator]')?.getAttribute('data-header-indicator')).toBe('idle');

    // Open Title menu and sort ascending
    fireEvent.click(titleHeaderBtn);
    const dialog = screen.getByRole('dialog', { name: 'Title column menu' });
    fireEvent.click(within(dialog).getByRole('button', { name: 'Sort ascending' }));

    expect(screen.queryByRole('dialog', { name: 'Title column menu' })).toBeNull();
    expect(titleTh.getAttribute('aria-sort')).toBe('ascending');
    expect(keyTh.getAttribute('aria-sort')).toBeNull();
    expect(titleHeaderBtn.querySelector('[data-header-indicator]')?.getAttribute('data-header-indicator')).toBe('sort');

    // Re-open and click Sort ascending again to clear sort
    fireEvent.click(titleHeaderBtn);
    fireEvent.click(screen.getByRole('button', { name: 'Sort ascending' }));
    expect(titleTh.getAttribute('aria-sort')).toBeNull();
    expect(titleHeaderBtn.querySelector('[data-header-indicator]')?.getAttribute('data-header-indicator')).toBe('idle');
  });

  it('debounces text filter, supports Radix Select filter without prematurely closing outer dialog, and shows sort-filter indicator', () => {
    vi.useFakeTimers();
    render(<InteractiveTableHarness />);

    // Text filter on Title
    const titleHeaderBtn = screen.getByTestId('data-table-header-title');
    fireEvent.click(titleHeaderBtn);
    const titleInput = screen.getByTestId('data-table-header-title-filter');
    fireEvent.change(titleInput, { target: { value: 'checkout' } });

    act(() => {
      vi.advanceTimersByTime(300);
    });

    expect(titleHeaderBtn.querySelector('[data-header-indicator]')?.getAttribute('data-header-indicator')).toBe('filter');
    expect(JSON.parse(screen.getByTestId('state-dump').textContent ?? '{}').filters.title).toBe(
      'checkout',
    );

    // Also sort Title -> combined sort-filter indicator
    fireEvent.click(screen.getByRole('button', { name: 'Sort descending' }));
    expect(titleHeaderBtn.querySelector('[data-header-indicator]')?.getAttribute('data-header-indicator')).toBe('sort-filter');

    // Select filter on Status (nested Radix Select listbox must not close outer dialog)
    const statusHeaderBtn = screen.getByTestId('data-table-header-status');
    fireEvent.click(statusHeaderBtn);
    const statusDialog = screen.getByRole('dialog', { name: 'Status column menu' });
    const selectTrigger = within(statusDialog).getByRole('combobox', { name: 'Filter Status' });
    fireEvent.click(selectTrigger);

    const listbox = screen.getByRole('listbox');
    fireEvent.pointerDown(within(listbox).getByRole('option', { name: 'Closed' }));
    fireEvent.click(within(listbox).getByRole('option', { name: 'Closed' }));

    expect(JSON.parse(screen.getByTestId('state-dump').textContent ?? '{}').filters.status).toBe(
      'closed',
    );
    expect(screen.getByRole('dialog', { name: 'Status column menu' })).toBeTruthy();

    // Escape closes the header menu
    fireEvent.keyDown(window, { key: 'Escape' });
    expect(screen.queryByRole('dialog', { name: 'Status column menu' })).toBeNull();
  });

  it('toggles optional columns via ColumnPicker, persists departures, supports multi-select filter, and drops stranded sort/filter when hiding a column', () => {
    render(<InteractiveTableHarness />);

    // Initial visible columns exclude optional `tags` and `active`
    expect(JSON.parse(screen.getByTestId('state-dump').textContent ?? '{}').visible).toEqual([
      'key',
      'title',
      'status',
    ]);

    // Sort by Status first
    fireEvent.click(screen.getByTestId('data-table-header-status'));
    fireEvent.click(screen.getByRole('button', { name: 'Sort ascending' }));
    expect(JSON.parse(screen.getByTestId('state-dump').textContent ?? '{}').sort).toEqual({
      field: 'status',
      direction: 'asc',
    });

    // Open ColumnPicker: enable Tags, hide Status
    fireEvent.click(screen.getByRole('button', { name: 'Columns' }));
    const picker = screen.getByRole('dialog', { name: 'Column visibility' });
    fireEvent.click(within(picker).getByLabelText('Tags'));
    fireEvent.click(within(picker).getByLabelText('Status'));
    fireEvent.keyDown(window, { key: 'Escape' });

    const stateAfterToggle = JSON.parse(screen.getByTestId('state-dump').textContent ?? '{}');
    expect(stateAfterToggle.visible).toEqual(['key', 'title', 'tags']);
    // Stranded sort on hidden Status column must be cleared automatically
    expect(stateAfterToggle.sort).toBeNull();

    // Only departures from defaults are stored in localStorage
    expect(JSON.parse(window.localStorage.getItem('kinet.columns.test-table') ?? '{}')).toEqual({
      status: false,
      tags: true,
    });

    // Use multi-select checkbox filter on newly visible Tags column
    fireEvent.click(screen.getByTestId('data-table-header-tags'));
    const tagsMenu = screen.getByRole('dialog', { name: 'Tags column menu' });
    fireEvent.click(within(tagsMenu).getByLabelText('Payments'));
    fireEvent.click(within(tagsMenu).getByLabelText('Edge'));
    expect(JSON.parse(screen.getByTestId('state-dump').textContent ?? '{}').filters.tags).toEqual([
      'payments',
      'edge',
    ]);
    fireEvent.click(within(tagsMenu).getByRole('button', { name: 'Clear' }));
    expect(
      JSON.parse(screen.getByTestId('state-dump').textContent ?? '{}').filters.tags,
    ).toBeUndefined();

    // Reset to default via ColumnPicker clears localStorage entry
    fireEvent.click(screen.getByRole('button', { name: 'Columns' }));
    fireEvent.click(screen.getByRole('button', { name: 'Reset to default' }));
    expect(window.localStorage.getItem('kinet.columns.test-table')).toBeNull();
    expect(JSON.parse(screen.getByTestId('state-dump').textContent ?? '{}').visible).toEqual([
      'key',
      'title',
      'status',
    ]);
  });

  it('supports virtualized rows and row click selection', () => {
    const onRowClick = vi.fn();
    render(<InteractiveTableHarness virtualize={true} onRowClick={onRowClick} />);

    const rows = screen.getAllByTestId('data-table-row');
    expect(rows).toHaveLength(2);
    expect(rows[0].getAttribute('data-state')).toBe('selected');

    fireEvent.click(rows[1]);
    expect(onRowClick).toHaveBeenCalledWith(SAMPLE_ROWS[1]);
    expect(rows[1].getAttribute('data-state')).toBe('selected');
  });

  it('renders TruncatedCell without tooltip when not overflowing', () => {
    render(
      <TooltipProvider>
        <TruncatedCell>Short text</TruncatedCell>
      </TooltipProvider>,
    );
    expect(screen.getByText('Short text').className).toContain('truncate');
  });
});
