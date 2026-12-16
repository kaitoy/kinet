import { X } from 'lucide-react';
import { type KeyboardEvent, type ReactNode, useEffect, useId, useRef } from 'react';
import { cn } from '@/lib/utils';
import type { TicketType } from '@/shared/types';

/** Reserved tab ID for the pinned, non-closable Ticket List tab. */
export const LIST_TAB_ID = 'list' as const;

/** Metadata for an open closable Ticket Detail tab. */
export interface WorkspaceTabEntry {
  id: string;
  ticket_key: string;
  title: string;
  ticket_type?: TicketType;
}

/** Pending programmatic focus request for a specific tab button. */
export interface TabFocusRequest {
  tabId: string;
  seq: number;
}

/** Props for {@link WorkspaceTabs}. */
export interface WorkspaceTabsProps {
  /** Currently active tab ID (`LIST_TAB_ID` or an open ticket ID). */
  activeTabId: string;
  /** Ordered list of open closable ticket detail tabs. */
  openTabs: readonly WorkspaceTabEntry[];
  /** Called when the operator activates a tab (click or keyboard navigation). */
  onSelectTab: (tabId: string) => void;
  /** Called when the operator closes a detail tab (close button, middle-click, or Delete/Backspace). */
  onCloseTab: (ticketId: string, options?: { focusAdjacent?: boolean }) => void;
  /** Optional focus request used after closing tabs to move focus to the adjacent tab. */
  focusRequest?: TabFocusRequest | null;
  /** Content rendered inside the pinned Ticket List tabpanel. */
  listPanel: ReactNode;
  /** Content rendered inside the active Ticket Detail tabpanel. */
  detailPanel: ReactNode;
}

function scrollTabIntoViewSafe(element: HTMLElement | null): void {
  if (!element || typeof element.scrollIntoView !== 'function') {
    return;
  }
  try {
    element.scrollIntoView({
      block: 'nearest',
      inline: 'nearest',
      container: 'nearest',
    } as ScrollIntoViewOptions);
  } catch {
    element.scrollIntoView({ block: 'nearest', inline: 'nearest' });
  }
}

const TAB_BUTTON_CLASS =
  "relative flex min-h-10 min-w-0 flex-1 cursor-pointer items-center gap-1.5 border-0 bg-transparent py-2 ps-3.5 text-start text-sm font-semibold text-muted-foreground hover:text-foreground aria-selected:text-primary aria-selected:after:content-[''] aria-selected:after:absolute aria-selected:after:inset-x-0 aria-selected:after:bottom-0 aria-selected:after:border-b-[3px] aria-selected:after:border-b-primary focus-visible:outline-none focus-visible:ring-[length:var(--focus-ring-width)] focus-visible:ring-inset focus-visible:ring-ring forced-colors:focus-visible:outline forced-colors:focus-visible:outline-2 forced-colors:focus-visible:-outline-offset-2 [@media(pointer:coarse)]:min-h-[3.25rem]";

/**
 * Accessible WAI-ARIA tabbed workspace shell with a pinned Ticket List tab
 * and closable Ticket Detail tabs supporting roving tabindex, arrow/Home/End
 * navigation, middle-click close, and adjacent-tab focus management.
 */
export function WorkspaceTabs({
  activeTabId,
  openTabs,
  onSelectTab,
  onCloseTab,
  focusRequest,
  listPanel,
  detailPanel,
}: WorkspaceTabsProps) {
  const idPrefix = useId();
  const tabRefs = useRef<Map<string, HTMLButtonElement>>(new Map());

  const allTabIds = [LIST_TAB_ID, ...openTabs.map((tab) => tab.id)];
  const listTabId = `${idPrefix}-tab-list`;
  const listPanelId = `${idPrefix}-panel-list`;
  const detailPanelId = `${idPrefix}-panel-detail`;
  const isListActive = activeTabId === LIST_TAB_ID;
  const activeDetailTab = isListActive
    ? null
    : (openTabs.find((tab) => tab.id === activeTabId) ?? null);

  function setTabButtonRef(tabId: string, node: HTMLButtonElement | null) {
    if (node) {
      tabRefs.current.set(tabId, node);
    } else {
      tabRefs.current.delete(tabId);
    }
  }

  useEffect(() => {
    scrollTabIntoViewSafe(tabRefs.current.get(activeTabId) ?? null);
  }, [activeTabId]);

  useEffect(() => {
    if (!focusRequest) {
      return;
    }
    const targetButton = tabRefs.current.get(focusRequest.tabId);
    if (targetButton) {
      targetButton.focus();
      scrollTabIntoViewSafe(targetButton);
    }
  }, [focusRequest]);

  function activateAndFocusTab(targetTabId: string) {
    onSelectTab(targetTabId);
    const targetButton = tabRefs.current.get(targetTabId);
    if (targetButton) {
      targetButton.focus();
      scrollTabIntoViewSafe(targetButton);
    }
  }

  function handleTabKeyDown(event: KeyboardEvent<HTMLButtonElement>, tabId: string) {
    const currentIndex = allTabIds.indexOf(tabId);
    if (currentIndex < 0) {
      return;
    }

    if (event.key === 'ArrowRight') {
      event.preventDefault();
      const nextId = allTabIds[(currentIndex + 1) % allTabIds.length];
      activateAndFocusTab(nextId);
    } else if (event.key === 'ArrowLeft') {
      event.preventDefault();
      const prevId = allTabIds[(currentIndex - 1 + allTabIds.length) % allTabIds.length];
      activateAndFocusTab(prevId);
    } else if (event.key === 'Home') {
      event.preventDefault();
      activateAndFocusTab(allTabIds[0]);
    } else if (event.key === 'End') {
      event.preventDefault();
      activateAndFocusTab(allTabIds[allTabIds.length - 1]);
    } else if ((event.key === 'Delete' || event.key === 'Backspace') && tabId !== LIST_TAB_ID) {
      event.preventDefault();
      onCloseTab(tabId, { focusAdjacent: true });
    }
  }

  return (
    <div className="flex min-h-0 min-w-0 flex-1 flex-col overflow-hidden rounded-[var(--radius-panel)] border border-border bg-card">
      <div className="min-w-0 border-b border-border bg-muted">
        <div
          role="tablist"
          aria-label="Open workspace views"
          className="flex flex-nowrap items-stretch overflow-x-auto overscroll-x-contain [scroll-snap-type:inline_proximity]"
        >
          <div
            className={cn(
              'relative inline-flex shrink-0 snap-start items-stretch border-e border-border',
              isListActive ? 'bg-card' : 'bg-transparent',
            )}
          >
            <button
              ref={(node) => setTabButtonRef(LIST_TAB_ID, node)}
              id={listTabId}
              type="button"
              role="tab"
              aria-selected={isListActive}
              aria-controls={listPanelId}
              tabIndex={isListActive ? 0 : -1}
              className={cn(TAB_BUTTON_CLASS, 'pe-3.5')}
              onClick={() => onSelectTab(LIST_TAB_ID)}
              onKeyDown={(event) => handleTabKeyDown(event, LIST_TAB_ID)}
            >
              <span className="whitespace-nowrap">Ticket List</span>
            </button>
          </div>

          {openTabs.map((tab) => {
            const isSelected = activeTabId === tab.id;
            const tabElementId = `${idPrefix}-tab-${tab.id}`;

            return (
              <div
                key={tab.id}
                className={cn(
                  'relative inline-flex flex-[0_1_auto] snap-start items-stretch border-e border-border',
                  isSelected
                    ? 'min-w-max max-w-[22rem] bg-card'
                    : 'min-w-[8.5rem] max-w-64 bg-transparent',
                )}
                onMouseDown={(event) => {
                  if (event.button === 1) {
                    event.preventDefault();
                  }
                }}
                onAuxClick={(event) => {
                  if (event.button === 1) {
                    event.preventDefault();
                    onCloseTab(tab.id, { focusAdjacent: isSelected });
                  }
                }}
              >
                <button
                  ref={(node) => setTabButtonRef(tab.id, node)}
                  id={tabElementId}
                  type="button"
                  role="tab"
                  aria-selected={isSelected}
                  aria-controls={detailPanelId}
                  tabIndex={isSelected ? 0 : -1}
                  className={cn(TAB_BUTTON_CLASS, 'pe-2')}
                  title={`${tab.ticket_key} · ${tab.title}`}
                  onClick={() => onSelectTab(tab.id)}
                  onKeyDown={(event) => handleTabKeyDown(event, tab.id)}
                >
                  <span className="shrink-0 font-mono text-[0.8125rem] font-semibold text-primary tabular-nums">
                    {tab.ticket_key}
                  </span>
                  <span className="shrink-0 text-muted-foreground" aria-hidden="true">
                    ·
                  </span>
                  <span className="min-w-0 truncate">{tab.title}</span>
                </button>
                <button
                  type="button"
                  tabIndex={isSelected ? 0 : -1}
                  aria-label={`Close ${tab.ticket_key}`}
                  title={`Close ${tab.ticket_key} (Alt+W)`}
                  onClick={() => onCloseTab(tab.id, { focusAdjacent: isSelected })}
                  className="me-1.5 inline-flex size-[26px] shrink-0 cursor-pointer items-center justify-center self-center rounded-[var(--radius-control)] border border-transparent bg-transparent text-muted-foreground hover:border-border hover:bg-muted hover:text-foreground focus-visible:outline-none focus-visible:ring-[length:var(--focus-ring-width)] focus-visible:ring-inset focus-visible:ring-ring forced-colors:focus-visible:outline forced-colors:focus-visible:outline-2 forced-colors:focus-visible:-outline-offset-2 [@media(pointer:coarse)]:size-11"
                >
                  <X className="size-3.5" aria-hidden="true" focusable="false" />
                </button>
              </div>
            );
          })}
        </div>
      </div>

      <div className="flex min-h-0 flex-1 flex-col">
        <div
          id={listPanelId}
          role="tabpanel"
          aria-labelledby={listTabId}
          hidden={!isListActive}
          className={cn('min-h-0 flex-1 flex-col', isListActive ? 'flex' : 'hidden')}
        >
          {listPanel}
        </div>

        <div
          id={detailPanelId}
          role="tabpanel"
          aria-labelledby={activeDetailTab ? `${idPrefix}-tab-${activeDetailTab.id}` : listTabId}
          hidden={isListActive || !activeDetailTab}
          className={cn(
            'min-h-0 flex-1 flex-col [&>.ops-detail-pane]:flex-1 [&>.ops-detail-pane]:rounded-none [&>.ops-detail-pane]:border-0',
            !isListActive && activeDetailTab ? 'flex' : 'hidden',
          )}
        >
          {activeDetailTab ? detailPanel : null}
        </div>
      </div>
    </div>
  );
}
