import { useState } from 'react';
import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { SELECT_EMPTY_VALUE, fromSelectValue, toSelectValue } from '@/lib/utils';
import { Alert, AlertDescription, AlertTitle } from '../alert';
import {
  AlertDialog,
  AlertDialogAction,
  AlertDialogCancel,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogFooter,
  AlertDialogHeader,
  AlertDialogTitle,
  AlertDialogTrigger,
} from '../alert-dialog';
import { Badge } from '../badge';
import { Button } from '../button';
import {
  Card,
  CardAction,
  CardContent,
  CardDescription,
  CardFooter,
  CardHeader,
  CardTitle,
} from '../card';
import { Checkbox } from '../checkbox';
import {
  Command,
  CommandDialog,
  CommandEmpty,
  CommandGroup,
  CommandInput,
  CommandItem,
  CommandList,
  CommandSeparator,
  CommandShortcut,
} from '../command';
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
  DialogTrigger,
} from '../dialog';
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuGroup,
  DropdownMenuItem,
  DropdownMenuLabel,
  DropdownMenuRadioGroup,
  DropdownMenuRadioItem,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from '../dropdown-menu';
import { Input } from '../input';
import { Label } from '../label';
import {
  Select,
  SelectContent,
  SelectGroup,
  SelectItem,
  SelectLabel,
  SelectSeparator,
  SelectTrigger,
  SelectValue,
} from '../select';
import { Separator } from '../separator';
import { Skeleton } from '../skeleton';
import { Switch } from '../switch';
import {
  Table,
  TableBody,
  TableCaption,
  TableCell,
  TableFooter,
  TableHead,
  TableHeader,
  TableRow,
} from '../table';
import { Tabs, TabsContent, TabsList, TabsTrigger } from '../tabs';
import { Textarea } from '../textarea';
import { Tooltip, TooltipContent, TooltipProvider, TooltipTrigger } from '../tooltip';

afterEach(() => {
  cleanup();
});

describe('Button', () => {
  it('renders variants and workspace-aware or compact sizes cleanly', () => {
    render(
      <div>
        <Button>Primary</Button>
        <Button variant="destructive">Delete</Button>
        <Button variant="outline" size="compact">
          Filter
        </Button>
      </div>,
    );

    const primary = screen.getByRole('button', { name: 'Primary' });
    expect(primary.getAttribute('data-slot')).toBe('button');
    expect(primary.className).toContain('h-[var(--control-height)]');
    expect(primary.className).toContain('bg-primary');
    expect(primary.className).toContain('focus-visible:ring-[length:var(--focus-ring-width)]');

    const destructive = screen.getByRole('button', { name: 'Delete' });
    expect(destructive.className).toContain('bg-destructive');

    const compact = screen.getByRole('button', { name: 'Filter' });
    expect(compact.className).toContain('h-8');
    expect(compact.className).toContain('bg-card');
  });

  it('supports asChild via Radix Slot without rendering a nested button', () => {
    render(
      <Button asChild variant="link">
        <a href="/portal/new">New ticket</a>
      </Button>,
    );

    const link = screen.getByRole('link', { name: 'New ticket' });
    expect(link.tagName).toBe('A');
    expect(link.getAttribute('href')).toBe('/portal/new');
    expect(link.getAttribute('data-slot')).toBe('button');
    expect(screen.queryByRole('button')).toBeNull();
  });
});

describe('Form controls (Input, Textarea, Label, Checkbox, Switch)', () => {
  it('associates Label with Input and Textarea and preserves focus-visible tokens', () => {
    render(
      <div>
        <Label htmlFor="ticket-title">Title</Label>
        <Input id="ticket-title" placeholder="Brief summary" />
        <Label htmlFor="ticket-desc">Description</Label>
        <Textarea id="ticket-desc" placeholder="Details" />
      </div>,
    );

    const input = screen.getByLabelText('Title') as HTMLInputElement;
    expect(input.getAttribute('data-slot')).toBe('input');
    expect(input.className).toContain('h-[var(--control-height)]');
    expect(input.className).toContain('focus-visible:ring-[length:var(--focus-ring-width)]');

    const textarea = screen.getByLabelText('Description') as HTMLTextAreaElement;
    expect(textarea.getAttribute('data-slot')).toBe('textarea');
    expect(textarea.className).toContain('focus-visible:ring-[length:var(--focus-ring-width)]');
  });

  it('toggles Checkbox and Switch accessible states on click', () => {
    const onCheck = vi.fn();
    const onSwitch = vi.fn();

    render(
      <div>
        <Checkbox aria-label="Requester visible" onCheckedChange={onCheck} />
        <Switch aria-label="External requester" onCheckedChange={onSwitch} />
      </div>,
    );

    const checkbox = screen.getByRole('checkbox', { name: 'Requester visible' });
    expect(checkbox.getAttribute('aria-checked')).toBe('false');
    fireEvent.click(checkbox);
    expect(checkbox.getAttribute('aria-checked')).toBe('true');
    expect(onCheck).toHaveBeenCalledWith(true);

    const sw = screen.getByRole('switch', { name: 'External requester' });
    expect(sw.getAttribute('aria-checked')).toBe('false');
    fireEvent.click(sw);
    expect(sw.getAttribute('aria-checked')).toBe('true');
    expect(onSwitch).toHaveBeenCalledWith(true);
  });
});

describe('Select with empty-value sentinel round-trip', () => {
  function FilterSelectProbe({ onDomainChange }: { onDomainChange: (val: string) => void }) {
    const [value, setValue] = useState<string>('');
    return (
      <Select
        value={toSelectValue(value)}
        onValueChange={(next) => {
          const domainValue = fromSelectValue(next);
          setValue(domainValue);
          onDomainChange(domainValue);
        }}
      >
        <SelectTrigger aria-label="Priority filter" size="compact">
          <SelectValue placeholder="All priorities" />
        </SelectTrigger>
        <SelectContent>
          <SelectGroup>
            <SelectLabel>Priority</SelectLabel>
            <SelectItem value={toSelectValue('')}>All priorities</SelectItem>
            <SelectSeparator />
            <SelectItem value="urgent">Urgent</SelectItem>
            <SelectItem value="low">Low</SelectItem>
          </SelectGroup>
        </SelectContent>
      </Select>
    );
  }

  it('opens Select, picks an option, and round-trips SELECT_EMPTY_VALUE back to empty string without throwing', () => {
    const onDomainChange = vi.fn();
    render(<FilterSelectProbe onDomainChange={onDomainChange} />);

    const trigger = screen.getByRole('combobox', { name: 'Priority filter' });
    expect(trigger.getAttribute('data-slot')).toBe('select-trigger');
    expect(trigger.className).toContain('h-8');

    fireEvent.click(trigger);

    const listbox = screen.getByRole('listbox');
    const contentEl = listbox.closest('[data-slot="select-content"]');
    expect(contentEl).not.toBeNull();
    expect(contentEl?.className).toContain('z-50');
    expect(contentEl?.className).toContain('bg-popover');
    expect(contentEl?.className).not.toContain('backdrop-blur');

    fireEvent.click(within(listbox).getByRole('option', { name: 'Urgent' }));
    expect(onDomainChange).toHaveBeenLastCalledWith('urgent');
    expect(trigger.textContent).toContain('Urgent');

    fireEvent.click(trigger);
    const reopenedListbox = screen.getByRole('listbox');
    fireEvent.click(within(reopenedListbox).getByRole('option', { name: 'All priorities' }));
    expect(SELECT_EMPTY_VALUE).toBe('__empty__');
    expect(onDomainChange).toHaveBeenLastCalledWith('');
    expect(trigger.textContent).toContain('All priorities');
  });
});

describe('Dialog and AlertDialog', () => {
  it('renders Dialog at z-50 with scrim overlay and closes on Escape and close button', () => {
    render(
      <Dialog>
        <DialogTrigger asChild>
          <Button>Open dialog</Button>
        </DialogTrigger>
        <DialogContent>
          <DialogHeader>
            <DialogTitle>Create Ticket</DialogTitle>
            <DialogDescription>Fill in the ticket fields below.</DialogDescription>
          </DialogHeader>
          <DialogFooter>
            <Button variant="outline">Done</Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>,
    );

    fireEvent.click(screen.getByRole('button', { name: 'Open dialog' }));

    const dialog = screen.getByRole('dialog', { name: 'Create Ticket' });
    expect(dialog.getAttribute('data-slot')).toBe('dialog-content');
    expect(dialog.className).toContain('z-50');
    expect(dialog.className).toContain('bg-card');
    expect(dialog.className).not.toContain('backdrop-blur');

    const overlay = document.querySelector('[data-slot="dialog-overlay"]');
    expect(overlay).not.toBeNull();
    expect(overlay?.className).toContain('z-50');
    expect(overlay?.className).toContain('bg-[var(--color-scrim)]');
    expect(overlay?.className).not.toContain('backdrop-blur');

    fireEvent.click(screen.getByRole('button', { name: 'Close' }));
    expect(screen.queryByRole('dialog')).toBeNull();

    // Re-open and close with Escape
    fireEvent.click(screen.getByRole('button', { name: 'Open dialog' }));
    const reopened = screen.getByRole('dialog', { name: 'Create Ticket' });
    fireEvent.keyDown(reopened, { key: 'Escape' });
    expect(screen.queryByRole('dialog')).toBeNull();
  });

  it('renders AlertDialog with alertdialog role at z-50 and closes on Cancel', () => {
    const onConfirm = vi.fn();
    render(
      <AlertDialog>
        <AlertDialogTrigger asChild>
          <Button variant="destructive">Deactivate user</Button>
        </AlertDialogTrigger>
        <AlertDialogContent>
          <AlertDialogHeader>
            <AlertDialogTitle>Confirm deactivation</AlertDialogTitle>
            <AlertDialogDescription>This revokes active sessions immediately.</AlertDialogDescription>
          </AlertDialogHeader>
          <AlertDialogFooter>
            <AlertDialogCancel>Cancel</AlertDialogCancel>
            <AlertDialogAction onClick={onConfirm}>Confirm</AlertDialogAction>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>,
    );

    fireEvent.click(screen.getByRole('button', { name: 'Deactivate user' }));

    const alertDialog = screen.getByRole('alertdialog', { name: 'Confirm deactivation' });
    expect(alertDialog.getAttribute('data-slot')).toBe('alert-dialog-content');
    expect(alertDialog.className).toContain('z-50');

    const overlay = document.querySelector('[data-slot="alert-dialog-overlay"]');
    expect(overlay?.className).toContain('bg-[var(--color-scrim)]');
    expect(overlay?.className).not.toContain('backdrop-blur');

    fireEvent.click(screen.getByRole('button', { name: 'Cancel' }));
    expect(screen.queryByRole('alertdialog')).toBeNull();
    expect(onConfirm).not.toHaveBeenCalled();
  });
});

describe('DropdownMenu', () => {
  it('switches DropdownMenuRadioGroup item and calls onValueChange', () => {
    const onThemeChange = vi.fn();

    function ThemeMenuProbe() {
      const [theme, setTheme] = useState('system');
      return (
        <DropdownMenu>
          <DropdownMenuTrigger asChild>
            <Button variant="outline">Color theme</Button>
          </DropdownMenuTrigger>
          <DropdownMenuContent>
            <DropdownMenuLabel>Appearance</DropdownMenuLabel>
            <DropdownMenuSeparator />
            <DropdownMenuRadioGroup
              value={theme}
              onValueChange={(val) => {
                setTheme(val);
                onThemeChange(val);
              }}
            >
              <DropdownMenuRadioItem value="system">System</DropdownMenuRadioItem>
              <DropdownMenuRadioItem value="light">Light</DropdownMenuRadioItem>
              <DropdownMenuRadioItem value="dark">Dark</DropdownMenuRadioItem>
            </DropdownMenuRadioGroup>
            <DropdownMenuSeparator />
            <DropdownMenuGroup>
              <DropdownMenuItem>Preferences</DropdownMenuItem>
            </DropdownMenuGroup>
          </DropdownMenuContent>
        </DropdownMenu>
      );
    }

    render(<ThemeMenuProbe />);

    const trigger = screen.getByRole('button', { name: 'Color theme' });
    fireEvent.keyDown(trigger, { key: 'Enter' });

    const menu = screen.getByRole('menu');
    expect(menu.getAttribute('data-slot')).toBe('dropdown-menu-content');
    expect(menu.className).toContain('z-50');
    expect(menu.className).toContain('bg-popover');
    expect(menu.className).not.toContain('backdrop-blur');

    const systemRadio = within(menu).getByRole('menuitemradio', { name: 'System' });
    const darkRadio = within(menu).getByRole('menuitemradio', { name: 'Dark' });
    expect(systemRadio.getAttribute('aria-checked')).toBe('true');
    expect(darkRadio.getAttribute('aria-checked')).toBe('false');

    fireEvent.click(darkRadio);
    expect(onThemeChange).toHaveBeenCalledWith('dark');
  });
});

describe('Layout, Data Display, Tabs, Tooltip, and CommandDialog', () => {
  it('renders Card, Badge, Alert, Separator, and Skeleton with semantic roles and data-slot attributes', () => {
    render(
      <div>
        <Card>
          <CardHeader>
            <CardTitle>Queue Summary</CardTitle>
            <CardDescription>Live ticket counts</CardDescription>
            <CardAction>
              <Badge variant="secondary">12 open</Badge>
            </CardAction>
          </CardHeader>
          <CardContent>
            <Skeleton data-testid="loading-bar" className="h-4 w-32" />
            <Separator decorative={false} />
          </CardContent>
          <CardFooter>Updated just now</CardFooter>
        </Card>
        <Alert variant="destructive">
          <AlertTitle>Sync conflict</AlertTitle>
          <AlertDescription>Status changed on the server.</AlertDescription>
        </Alert>
      </div>,
    );

    expect(document.querySelector('[data-slot="card"]')).not.toBeNull();
    expect(screen.getByText('Queue Summary').getAttribute('data-slot')).toBe('card-title');
    expect(screen.getByText('12 open').getAttribute('data-slot')).toBe('badge');
    expect(screen.getByTestId('loading-bar').getAttribute('data-slot')).toBe('skeleton');
    expect(screen.getByRole('separator')).not.toBeNull();

    const alert = screen.getByRole('alert');
    expect(alert.getAttribute('data-slot')).toBe('alert');
    expect(alert.textContent).toContain('Sync conflict');
    expect(alert.textContent).toContain('Status changed on the server.');
  });

  it('renders Table with semantic thead, th scope=col, tbody, tfoot, and caption', () => {
    render(
      <Table>
        <TableCaption>Active operators</TableCaption>
        <TableHeader>
          <TableRow>
            <TableHead>Name</TableHead>
            <TableHead>Role</TableHead>
          </TableRow>
        </TableHeader>
        <TableBody>
          <TableRow>
            <TableCell>Alice</TableCell>
            <TableCell>Operator</TableCell>
          </TableRow>
        </TableBody>
        <TableFooter>
          <TableRow>
            <TableCell colSpan={2}>1 total</TableCell>
          </TableRow>
        </TableFooter>
      </Table>,
    );

    expect(screen.getByRole('table')).not.toBeNull();
    expect(screen.getByText('Active operators').tagName).toBe('CAPTION');
    const nameHeader = screen.getByRole('columnheader', { name: 'Name' });
    expect(nameHeader.getAttribute('scope')).toBe('col');
    expect(screen.getByRole('cell', { name: 'Alice' })).not.toBeNull();
  });

  it('switches Tabs panels cleanly with zero delay', () => {
    render(
      <Tabs defaultValue="fields">
        <TabsList>
          <TabsTrigger value="fields">Fields</TabsTrigger>
          <TabsTrigger value="audit">Schema Audit Log</TabsTrigger>
        </TabsList>
        <TabsContent value="fields">Fields panel</TabsContent>
        <TabsContent value="audit">Audit log panel</TabsContent>
      </Tabs>,
    );

    const fieldsTab = screen.getByRole('tab', { name: 'Fields' });
    const auditTab = screen.getByRole('tab', { name: 'Schema Audit Log' });
    expect(fieldsTab.getAttribute('aria-selected')).toBe('true');
    expect(screen.getByRole('tabpanel').textContent).toBe('Fields panel');

    // Radix Tabs activates on mouseDown / keyDown
    fireEvent.mouseDown(auditTab, { button: 0 });
    fireEvent.click(auditTab);
    expect(auditTab.getAttribute('aria-selected')).toBe('true');
    expect(screen.getByRole('tabpanel').textContent).toBe('Audit log panel');
  });

  it('renders TooltipContent at z-50 when opened', async () => {
    render(
      <TooltipProvider delayDuration={0}>
        <Tooltip defaultOpen>
          <TooltipTrigger asChild>
            <Button size="icon" aria-label="Help">
              ?
            </Button>
          </TooltipTrigger>
          <TooltipContent>Press Ctrl+K to open commands</TooltipContent>
        </Tooltip>
      </TooltipProvider>,
    );

    const tooltip = await waitFor(() => screen.getByRole('tooltip'));
    expect(tooltip.textContent).toContain('Press Ctrl+K to open commands');
    const content = tooltip.closest('[data-slot="tooltip-content"]');
    expect(content?.className).toContain('z-50');
    expect(content?.className).toContain('bg-popover');
    expect(content?.className).not.toContain('backdrop-blur');
  });

  it('renders CommandDialog with data-slot="command-dialog", shouldFilter pass-through, and closes on Escape', () => {
    const onSelect = vi.fn();
    const onOpenChange = vi.fn();

    render(
      <CommandDialog
        open
        onOpenChange={onOpenChange}
        shouldFilter={false}
        title="Command Palette"
        description="Jump to a ticket or run an action"
      >
        <CommandInput placeholder="Type a command or search..." />
        <CommandList>
          <CommandEmpty>No results found.</CommandEmpty>
          <CommandGroup heading="Actions">
            <CommandItem value="new-incident" onSelect={onSelect}>
              New Incident
              <CommandShortcut>C</CommandShortcut>
            </CommandItem>
          </CommandGroup>
          <CommandSeparator />
        </CommandList>
      </CommandDialog>,
    );

    const dialog = screen.getByRole('dialog');
    expect(dialog).not.toBeNull();
    const commandRoot = document.querySelector('[data-slot="command-dialog"]');
    expect(commandRoot).not.toBeNull();

    const searchInput = screen.getByPlaceholderText('Type a command or search...');
    expect(searchInput.getAttribute('data-slot')).toBe('command-input');

    const item = screen.getByRole('option', { name: /New Incident/i });
    fireEvent.click(item);
    expect(onSelect).toHaveBeenCalledWith('new-incident');

    fireEvent.keyDown(dialog, { key: 'Escape' });
    expect(onOpenChange).toHaveBeenCalledWith(false);
  });

  it('supports standalone Command with shouldFilter={false} and commandProps pass-through', () => {
    const onSelect = vi.fn();
    render(
      <Command shouldFilter={false} label="Quick jump">
        <CommandInput placeholder="Filter tickets..." />
        <CommandList>
          <CommandGroup heading="Tickets">
            <CommandItem value="INC-42" onSelect={onSelect}>
              INC-42 Gateway timeout
            </CommandItem>
          </CommandGroup>
        </CommandList>
      </Command>,
    );

    expect(document.querySelector('[data-slot="command"]')).not.toBeNull();
    fireEvent.click(screen.getByRole('option', { name: /INC-42/i }));
    expect(onSelect).toHaveBeenCalledWith('INC-42');
  });
});
