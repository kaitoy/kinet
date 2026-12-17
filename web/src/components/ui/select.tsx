import * as SelectPrimitive from '@radix-ui/react-select';
import { Check, ChevronDown, ChevronUp } from 'lucide-react';
import type { ComponentProps } from 'react';
import { cn } from '@/lib/utils';

/** Props for {@link Select}. */
export type SelectProps = ComponentProps<typeof SelectPrimitive.Root>;

/**
 * Accessible dropdown select root built on Radix UI. Translate empty domain values (`""`)
 * using `toSelectValue` and `fromSelectValue` from `@/lib/utils` at the UI boundary.
 */
export function Select({ ...props }: SelectProps) {
  return <SelectPrimitive.Root data-slot="select" {...props} />;
}

/** Props for {@link SelectGroup}. */
export type SelectGroupProps = ComponentProps<typeof SelectPrimitive.Group>;

/**
 * Semantic grouping container for related {@link SelectItem} options.
 */
export function SelectGroup({ ...props }: SelectGroupProps) {
  return <SelectPrimitive.Group data-slot="select-group" {...props} />;
}

/** Props for {@link SelectValue}. */
export type SelectValueProps = ComponentProps<typeof SelectPrimitive.Value>;

/**
 * Displays the currently selected option label or placeholder inside {@link SelectTrigger}.
 */
export function SelectValue({ ...props }: SelectValueProps) {
  return <SelectPrimitive.Value data-slot="select-value" {...props} />;
}

/** Props for {@link SelectTrigger}. */
export interface SelectTriggerProps extends ComponentProps<typeof SelectPrimitive.Trigger> {
  /** Control height preset (`default` follows `--control-height`; `sm`/`compact` render `h-8`). */
  size?: 'default' | 'sm' | 'compact';
}

/**
 * Interactive combobox trigger button opening the portaled {@link SelectContent} listbox.
 */
export function SelectTrigger({
  className,
  size = 'default',
  children,
  ...props
}: SelectTriggerProps) {
  return (
    <SelectPrimitive.Trigger
      data-slot="select-trigger"
      data-size={size}
      className={cn(
        "flex w-fit items-center justify-between gap-2 whitespace-nowrap rounded-[var(--radius-control)] border border-input bg-card px-3 py-1.5 text-sm text-foreground cursor-pointer transition-colors data-[placeholder]:text-muted-foreground [&_svg:not([class*='text-'])]:text-muted-foreground focus-visible:outline-none focus-visible:ring-[length:var(--focus-ring-width)] focus-visible:ring-ring focus-visible:border-ring aria-invalid:border-destructive aria-invalid:ring-destructive/25 disabled:cursor-not-allowed disabled:opacity-50 data-[size=default]:h-[var(--control-height)] data-[size=sm]:h-8 data-[size=sm]:text-xs data-[size=sm]:[@media(pointer:coarse)]:h-[var(--control-height)] data-[size=compact]:h-8 data-[size=compact]:px-2.5 data-[size=compact]:text-xs data-[size=compact]:[@media(pointer:coarse)]:h-[var(--control-height)] *:data-[slot=select-value]:line-clamp-1 *:data-[slot=select-value]:flex *:data-[slot=select-value]:items-center *:data-[slot=select-value]:gap-2 [&_svg]:pointer-events-none [&_svg]:shrink-0 [&_svg:not([class*='size-'])]:size-4",
        className,
      )}
      {...props}
    >
      {children}
      <SelectPrimitive.Icon asChild>
        <ChevronDown className="size-4 opacity-60" aria-hidden="true" />
      </SelectPrimitive.Icon>
    </SelectPrimitive.Trigger>
  );
}

/** Props for {@link SelectContent}. */
export type SelectContentProps = ComponentProps<typeof SelectPrimitive.Content>;

/**
 * Portaled, opaque `z-50` listbox surface displaying selectable options.
 */
export function SelectContent({
  className,
  children,
  position = 'popper',
  ...props
}: SelectContentProps) {
  return (
    <SelectPrimitive.Portal>
      <SelectPrimitive.Content
        data-slot="select-content"
        position={position}
        className={cn(
          'relative z-50 max-h-[var(--radix-select-content-available-height)] min-w-[8rem] origin-[var(--radix-select-content-transform-origin)] overflow-x-hidden overflow-y-auto rounded-[var(--radius-control)] border border-border bg-popover text-popover-foreground shadow-[var(--surfaces-shadow-dialog)] duration-150 data-[state=open]:animate-in data-[state=closed]:animate-out data-[state=closed]:fade-out-0 data-[state=open]:fade-in-0 data-[state=closed]:zoom-out-95 data-[state=open]:zoom-in-95 data-[side=bottom]:slide-in-from-top-2 data-[side=left]:slide-in-from-right-2 data-[side=right]:slide-in-from-left-2 data-[side=top]:slide-in-from-bottom-2',
          position === 'popper' &&
            'data-[side=bottom]:translate-y-1 data-[side=left]:-translate-x-1 data-[side=right]:translate-x-1 data-[side=top]:-translate-y-1',
          className,
        )}
        {...props}
      >
        <SelectScrollUpButton />
        <SelectPrimitive.Viewport
          className={cn(
            'p-1',
            position === 'popper' &&
              'h-[var(--radix-select-trigger-height)] w-full min-w-[var(--radix-select-trigger-width)] scroll-my-1',
          )}
        >
          {children}
        </SelectPrimitive.Viewport>
        <SelectScrollDownButton />
      </SelectPrimitive.Content>
    </SelectPrimitive.Portal>
  );
}

/** Props for {@link SelectLabel}. */
export type SelectLabelProps = ComponentProps<typeof SelectPrimitive.Label>;

/**
 * Non-interactive section heading inside a {@link SelectGroup}.
 */
export function SelectLabel({ className, ...props }: SelectLabelProps) {
  return (
    <SelectPrimitive.Label
      data-slot="select-label"
      className={cn('px-2 py-1.5 text-xs font-semibold text-muted-foreground', className)}
      {...props}
    />
  );
}

/** Props for {@link SelectItem}. */
export type SelectItemProps = ComponentProps<typeof SelectPrimitive.Item>;

/**
 * Selectable option row rendered inside {@link SelectContent}.
 */
export function SelectItem({ className, children, ...props }: SelectItemProps) {
  return (
    <SelectPrimitive.Item
      data-slot="select-item"
      className={cn(
        "relative flex w-full cursor-pointer items-center gap-2 rounded-[var(--radius-xs)] py-1.5 ps-2 pe-8 text-sm outline-none select-none focus:bg-accent focus:text-accent-foreground data-[disabled]:pointer-events-none data-[disabled]:opacity-50 [&_svg]:pointer-events-none [&_svg]:shrink-0 [&_svg:not([class*='size-'])]:size-4 *:[span]:last:flex *:[span]:last:items-center *:[span]:last:gap-2",
        className,
      )}
      {...props}
    >
      <span className="absolute end-2 flex size-3.5 items-center justify-center">
        <SelectPrimitive.ItemIndicator>
          <Check className="size-4" aria-hidden="true" />
        </SelectPrimitive.ItemIndicator>
      </span>
      <SelectPrimitive.ItemText>{children}</SelectPrimitive.ItemText>
    </SelectPrimitive.Item>
  );
}

/** Props for {@link SelectSeparator}. */
export type SelectSeparatorProps = ComponentProps<typeof SelectPrimitive.Separator>;

/**
 * Horizontal divider separating option groups inside {@link SelectContent}.
 */
export function SelectSeparator({ className, ...props }: SelectSeparatorProps) {
  return (
    <SelectPrimitive.Separator
      data-slot="select-separator"
      className={cn('-mx-1 my-1 h-px bg-border pointer-events-none', className)}
      {...props}
    />
  );
}

/** Props for {@link SelectScrollUpButton}. */
export type SelectScrollUpButtonProps = ComponentProps<typeof SelectPrimitive.ScrollUpButton>;

/**
 * Upward scroll affordance displayed when {@link SelectContent} overflows vertically.
 */
export function SelectScrollUpButton({ className, ...props }: SelectScrollUpButtonProps) {
  return (
    <SelectPrimitive.ScrollUpButton
      data-slot="select-scroll-up-button"
      className={cn('flex cursor-default items-center justify-center py-1 text-muted-foreground', className)}
      {...props}
    >
      <ChevronUp className="size-4" aria-hidden="true" />
    </SelectPrimitive.ScrollUpButton>
  );
}

/** Props for {@link SelectScrollDownButton}. */
export type SelectScrollDownButtonProps = ComponentProps<typeof SelectPrimitive.ScrollDownButton>;

/**
 * Downward scroll affordance displayed when {@link SelectContent} overflows vertically.
 */
export function SelectScrollDownButton({ className, ...props }: SelectScrollDownButtonProps) {
  return (
    <SelectPrimitive.ScrollDownButton
      data-slot="select-scroll-down-button"
      className={cn('flex cursor-default items-center justify-center py-1 text-muted-foreground', className)}
      {...props}
    >
      <ChevronDown className="size-4" aria-hidden="true" />
    </SelectPrimitive.ScrollDownButton>
  );
}
