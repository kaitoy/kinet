import * as TabsPrimitive from '@radix-ui/react-tabs';
import type { ComponentProps } from 'react';
import { cn } from '@/lib/utils';

/** Props for {@link Tabs}. */
export type TabsProps = ComponentProps<typeof TabsPrimitive.Root>;

/**
 * WAI-ARIA tabs container built on Radix UI with zero-delay local state switching.
 */
export function Tabs({ className, ...props }: TabsProps) {
  return (
    <TabsPrimitive.Root
      data-slot="tabs"
      className={cn('flex flex-col gap-2', className)}
      {...props}
    />
  );
}

/** Props for {@link TabsList}. */
export type TabsListProps = ComponentProps<typeof TabsPrimitive.List>;

/**
 * Horizontal tab trigger bar styled with workspace control height and muted track surface.
 */
export function TabsList({ className, ...props }: TabsListProps) {
  return (
    <TabsPrimitive.List
      data-slot="tabs-list"
      className={cn(
        'inline-flex h-[var(--control-height)] w-fit items-center justify-center rounded-[var(--radius-control)] border border-border bg-muted p-1 text-muted-foreground',
        className,
      )}
      {...props}
    />
  );
}

/** Props for {@link TabsTrigger}. */
export type TabsTriggerProps = ComponentProps<typeof TabsPrimitive.Trigger>;

/**
 * Individual tab button switching its associated {@link TabsContent} immediately (`0ms`).
 */
export function TabsTrigger({ className, ...props }: TabsTriggerProps) {
  return (
    <TabsPrimitive.Trigger
      data-slot="tabs-trigger"
      className={cn(
        'inline-flex h-full flex-1 cursor-pointer items-center justify-center gap-1.5 rounded-[calc(var(--radius-control)-2px)] border border-transparent px-3 py-1 text-sm font-medium whitespace-nowrap text-muted-foreground transition-none data-[state=active]:border-border data-[state=active]:bg-card data-[state=active]:text-foreground data-[state=active]:shadow-xs focus-visible:outline-none focus-visible:ring-[length:var(--focus-ring-width)] focus-visible:ring-ring focus-visible:ring-offset-2 focus-visible:ring-offset-background disabled:pointer-events-none disabled:opacity-50 [&_svg]:pointer-events-none [&_svg]:shrink-0 [&_svg:not([class*="size-"])]:size-4',
        className,
      )}
      {...props}
    />
  );
}

/** Props for {@link TabsContent}. */
export type TabsContentProps = ComponentProps<typeof TabsPrimitive.Content>;

/**
 * Panel container revealed when its matching {@link TabsTrigger} is active.
 */
export function TabsContent({ className, ...props }: TabsContentProps) {
  return (
    <TabsPrimitive.Content
      data-slot="tabs-content"
      className={cn(
        'flex-1 focus-visible:outline-none focus-visible:ring-[length:var(--focus-ring-width)] focus-visible:ring-ring',
        className,
      )}
      {...props}
    />
  );
}
