import type { ComponentProps } from 'react';
import { cn } from '@/lib/utils';

/** Props for {@link Table}. */
export type TableProps = ComponentProps<'table'>;

/**
 * Responsive horizontal-scrolling semantic `<table>` wrapper with crisp workspace borders.
 */
export function Table({ className, ...props }: TableProps) {
  return (
    <div data-slot="table-container" className="relative w-full overflow-x-auto">
      <table
        data-slot="table"
        className={cn('w-full caption-bottom text-sm', className)}
        {...props}
      />
    </div>
  );
}

/** Props for {@link TableHeader}. */
export type TableHeaderProps = ComponentProps<'thead'>;

/**
 * Table header group (`<thead>`) styling bottom cell borders.
 */
export function TableHeader({ className, ...props }: TableHeaderProps) {
  return (
    <thead
      data-slot="table-header"
      className={cn('[&_tr]:border-b [&_tr]:border-border', className)}
      {...props}
    />
  );
}

/** Props for {@link TableBody}. */
export type TableBodyProps = ComponentProps<'tbody'>;

/**
 * Table body group (`<tbody>`) omitting the trailing bottom border.
 */
export function TableBody({ className, ...props }: TableBodyProps) {
  return (
    <tbody
      data-slot="table-body"
      className={cn('[&_tr:last-child]:border-0', className)}
      {...props}
    />
  );
}

/** Props for {@link TableFooter}. */
export type TableFooterProps = ComponentProps<'tfoot'>;

/**
 * Summary table footer group (`<tfoot>`) rendered on a muted surface.
 */
export function TableFooter({ className, ...props }: TableFooterProps) {
  return (
    <tfoot
      data-slot="table-footer"
      className={cn('border-t border-border bg-muted font-medium [&>tr]:last:border-b-0', className)}
      {...props}
    />
  );
}

/** Props for {@link TableRow}. */
export type TableRowProps = ComponentProps<'tr'>;

/**
 * Semantic table row (`<tr>`) with subtle hover and selection state backgrounds.
 */
export function TableRow({ className, ...props }: TableRowProps) {
  return (
    <tr
      data-slot="table-row"
      className={cn(
        'border-b border-border transition-colors hover:bg-muted/60 data-[state=selected]:bg-accent',
        className,
      )}
      {...props}
    />
  );
}

/** Props for {@link TableHead}. */
export type TableHeadProps = ComponentProps<'th'>;

/**
 * Column or row header cell (`<th>`), defaulting `scope` to `"col"` for screen reader
 * table navigation.
 */
export function TableHead({ className, scope = 'col', ...props }: TableHeadProps) {
  return (
    <th
      data-slot="table-head"
      scope={scope}
      className={cn(
        'h-10 px-3 text-start align-middle font-semibold whitespace-nowrap text-muted-foreground [&:has([role=checkbox])]:pe-0 [&>[role=checkbox]]:translate-y-[2px]',
        className,
      )}
      {...props}
    />
  );
}

/** Props for {@link TableCell}. */
export type TableCellProps = ComponentProps<'td'>;

/**
 * Standard data cell (`<td>`) aligned to start with consistent padding.
 */
export function TableCell({ className, ...props }: TableCellProps) {
  return (
    <td
      data-slot="table-cell"
      className={cn(
        'p-3 align-middle whitespace-nowrap [&:has([role=checkbox])]:pe-0 [&>[role=checkbox]]:translate-y-[2px]',
        className,
      )}
      {...props}
    />
  );
}

/** Props for {@link TableCaption}. */
export type TableCaptionProps = ComponentProps<'caption'>;

/**
 * Accessible caption (`<caption>`) describing the contents of {@link Table}.
 */
export function TableCaption({ className, ...props }: TableCaptionProps) {
  return (
    <caption
      data-slot="table-caption"
      className={cn('mt-4 text-sm text-muted-foreground', className)}
      {...props}
    />
  );
}
