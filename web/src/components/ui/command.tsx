import { Command as CommandPrimitive } from 'cmdk';
import { Search } from 'lucide-react';
import type { ComponentProps } from 'react';
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogHeader,
  DialogTitle,
} from '@/components/ui/dialog';
import { cn } from '@/lib/utils';

/** Props for {@link Command}. */
export type CommandProps = ComponentProps<typeof CommandPrimitive>;

/**
 * Fast, keyboard-navigable command menu container powered by `cmdk`.
 */
export function Command({ className, ...props }: CommandProps) {
  return (
    <CommandPrimitive
      data-slot="command"
      className={cn(
        'flex h-full w-full flex-col overflow-hidden rounded-[var(--radius-control)] bg-popover text-popover-foreground',
        className,
      )}
      {...props}
    />
  );
}

/** Props for {@link CommandDialog}. */
export interface CommandDialogProps extends ComponentProps<typeof Dialog> {
  /** Accessible dialog title announced to screen readers (visually hidden). */
  title?: string;
  /** Accessible dialog description announced to screen readers (visually hidden). */
  description?: string;
  /** Optional class names merged onto the modal {@link DialogContent}. */
  className?: string;
  /** Whether to show the top-right close button inside the dialog. */
  showCloseButton?: boolean;
  /** Controls built-in `cmdk` client-side filtering (`false` delegates filtering to caller). */
  shouldFilter?: boolean;
  /** Additional props forwarded to the inner {@link Command} component. */
  commandProps?: CommandProps;
}

/**
 * Modal command palette combining Radix {@link Dialog} (`z-50`, `--color-scrim`) and
 * `cmdk` {@link Command} (`data-slot="command-dialog"`).
 */
export function CommandDialog({
  title = 'Command Palette',
  description = 'Search for a command or ticket...',
  children,
  className,
  showCloseButton = true,
  shouldFilter,
  commandProps,
  ...props
}: CommandDialogProps) {
  return (
    <Dialog {...props}>
      <DialogContent
        className={cn('overflow-hidden p-0', className)}
        showCloseButton={showCloseButton}
      >
        <DialogHeader className="sr-only">
          <DialogTitle>{title}</DialogTitle>
          <DialogDescription>{description}</DialogDescription>
        </DialogHeader>
        <Command
          data-slot="command-dialog"
          shouldFilter={shouldFilter}
          {...commandProps}
          className={cn(
            '[&_[cmdk-group-heading]]:px-2 [&_[cmdk-group-heading]]:font-semibold [&_[cmdk-group-heading]]:text-muted-foreground [&_[cmdk-group]]:px-2 [&_[cmdk-group]:not([hidden])_~[cmdk-group]]:pt-0 [&_[cmdk-input-wrapper]_svg]:h-5 [&_[cmdk-input-wrapper]_svg]:w-5 [&_[cmdk-input]]:h-12 [&_[cmdk-item]]:px-2 [&_[cmdk-item]]:py-2.5 [&_[cmdk-item]_svg]:h-4 [&_[cmdk-item]_svg]:w-4',
            showCloseButton && '[&_[data-slot=command-input-wrapper]]:h-12 [&_[data-slot=command-input-wrapper]]:pe-11',
            commandProps?.className,
          )}
        >
          {children}
        </Command>
      </DialogContent>
    </Dialog>
  );
}

/** Props for {@link CommandInput}. */
export type CommandInputProps = ComponentProps<typeof CommandPrimitive.Input>;

/**
 * Search input row for {@link Command} with leading search icon and inset `:focus-visible` ring.
 */
export function CommandInput({ className, ...props }: CommandInputProps) {
  return (
    <div
      data-slot="command-input-wrapper"
      className="flex h-11 items-center gap-2 border-b border-border px-3"
    >
      <Search className="size-4 shrink-0 text-muted-foreground" aria-hidden="true" />
      <CommandPrimitive.Input
        data-slot="command-input"
        className={cn(
          'flex h-10 w-full rounded-[var(--radius-control)] bg-transparent py-2.5 text-sm text-foreground placeholder:text-muted-foreground focus-visible:outline-none focus-visible:ring-[length:var(--focus-ring-width)] focus-visible:ring-ring focus-visible:ring-inset disabled:cursor-not-allowed disabled:opacity-50',
          className,
        )}
        {...props}
      />
    </div>
  );
}

/** Props for {@link CommandList}. */
export type CommandListProps = ComponentProps<typeof CommandPrimitive.List>;

/**
 * Scrollable listbox container holding {@link CommandGroup} and {@link CommandItem} rows.
 */
export function CommandList({ className, ...props }: CommandListProps) {
  return (
    <CommandPrimitive.List
      data-slot="command-list"
      className={cn('max-h-[300px] scroll-py-1 overflow-x-hidden overflow-y-auto', className)}
      {...props}
    />
  );
}

/** Props for {@link CommandEmpty}. */
export type CommandEmptyProps = ComponentProps<typeof CommandPrimitive.Empty>;

/**
 * Empty state message rendered when no command items match the active query.
 */
export function CommandEmpty({ className, ...props }: CommandEmptyProps) {
  return (
    <CommandPrimitive.Empty
      data-slot="command-empty"
      className={cn('py-6 text-center text-sm text-muted-foreground', className)}
      {...props}
    />
  );
}

/** Props for {@link CommandGroup}. */
export type CommandGroupProps = ComponentProps<typeof CommandPrimitive.Group>;

/**
 * Labeled section grouping related {@link CommandItem} options.
 */
export function CommandGroup({ className, ...props }: CommandGroupProps) {
  return (
    <CommandPrimitive.Group
      data-slot="command-group"
      className={cn(
        'overflow-hidden p-1 text-foreground [&_[cmdk-group-heading]]:px-2 [&_[cmdk-group-heading]]:py-1.5 [&_[cmdk-group-heading]]:text-xs [&_[cmdk-group-heading]]:font-semibold [&_[cmdk-group-heading]]:text-muted-foreground',
        className,
      )}
      {...props}
    />
  );
}

/** Props for {@link CommandSeparator}. */
export type CommandSeparatorProps = ComponentProps<typeof CommandPrimitive.Separator>;

/**
 * Horizontal hairline separating command groups inside {@link CommandList}.
 */
export function CommandSeparator({ className, ...props }: CommandSeparatorProps) {
  return (
    <CommandPrimitive.Separator
      data-slot="command-separator"
      className={cn('-mx-1 h-px bg-border', className)}
      {...props}
    />
  );
}

/** Props for {@link CommandItem}. */
export type CommandItemProps = ComponentProps<typeof CommandPrimitive.Item>;

/**
 * Interactive command option supporting arrow-key selection and pointer activation.
 */
export function CommandItem({ className, ...props }: CommandItemProps) {
  return (
    <CommandPrimitive.Item
      data-slot="command-item"
      className={cn(
        "relative flex cursor-pointer items-center gap-2 rounded-[var(--radius-xs)] px-2 py-1.5 text-sm outline-none select-none data-[selected=true]:bg-accent data-[selected=true]:text-accent-foreground data-[disabled=true]:pointer-events-none data-[disabled=true]:opacity-50 focus-visible:outline-none focus-visible:ring-[length:var(--focus-ring-width)] focus-visible:ring-ring [&_svg]:pointer-events-none [&_svg]:shrink-0 [&_svg:not([class*='size-'])]:size-4 [&_svg:not([class*='text-'])]:text-muted-foreground",
        className,
      )}
      {...props}
    />
  );
}

/** Props for {@link CommandShortcut}. */
export type CommandShortcutProps = ComponentProps<'span'>;

/**
 * Right-aligned monospace keyboard shortcut hint rendered inside {@link CommandItem}.
 */
export function CommandShortcut({ className, ...props }: CommandShortcutProps) {
  return (
    <span
      data-slot="command-shortcut"
      className={cn('ms-auto font-mono text-xs tracking-widest text-muted-foreground', className)}
      {...props}
    />
  );
}
