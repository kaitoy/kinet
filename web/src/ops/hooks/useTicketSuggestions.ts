import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import {
  apiFetch,
  getCurrentUser,
  getSessionEpoch,
  subscribeAuthSession,
} from '../../shared/api';
import type { DetailDraftValue } from '../../shared/ticketSchema';
import type {
  FieldSuggestion,
  LinkType,
  LinkedTicketSuggestion,
  TicketLinkRecord,
  TicketRecord,
  TicketSuggestionsRequest,
  TicketSuggestionsResponse,
} from '../../shared/types';

const DEFAULT_DEBOUNCE_MS = 600;

let decisionSuggestionsDisabled = false;
let lastObservedSessionEpoch = getSessionEpoch();
let lastObservedUserId: string | null = getCurrentUser()?.id ?? null;

subscribeAuthSession((session) => {
  const currentEpoch = getSessionEpoch();
  const nextUserId = session?.user?.id ?? null;
  if (
    session === null ||
    currentEpoch !== lastObservedSessionEpoch ||
    nextUserId !== lastObservedUserId
  ) {
    decisionSuggestionsDisabled = false;
    lastObservedSessionEpoch = currentEpoch;
    lastObservedUserId = nextUserId;
  }
});

/**
 * Resets the module-level Decision API disabled cache for deterministic unit tests.
 */
export function resetDecisionSuggestionsCacheForTests(): void {
  decisionSuggestionsDisabled = false;
  lastObservedSessionEpoch = getSessionEpoch();
  lastObservedUserId = getCurrentUser()?.id ?? null;
}

/**
 * Input parameters accepted by {@link useTicketSuggestions}.
 */
export interface UseTicketSuggestionsParams {
  /** Currently active ticket record, or `null` when no ticket is open. */
  ticket: TicketRecord | null;
  /** Current draft title in the ticket editor. */
  titleDraft: string;
  /** Current draft description in the ticket editor. */
  descriptionDraft: string;
  /** Current draft values for type-specific `details` fields. */
  detailsDraft: Record<string, DetailDraftValue>;
  /** Existing ticket links (both outgoing and incoming) for the active ticket. */
  links: TicketLinkRecord[];
  /** Suppresses suggestion fetching and output when `true` (e.g., closed or archived tickets). */
  readOnly?: boolean;
  /** Debounce delay in milliseconds for same-ticket draft edits (defaults to `600`). */
  debounceMs?: number;
}

/**
 * Live-filtered Decision API suggestions and dismissal handlers returned by {@link useTicketSuggestions}.
 */
export interface UseTicketSuggestionsResult {
  /** Suggested priority when distinct from current ticket priority and not dismissed. */
  prioritySuggestion: FieldSuggestion | null;
  /** Map of `details` field key to suggested enum value, excluding persisted or dismissed values. */
  detailSuggestions: Record<string, FieldSuggestion>;
  /** Suggested candidate ticket links excluding already-linked tickets and dismissed suggestions. */
  linkedTicketSuggestions: LinkedTicketSuggestion[];
  /** Whether a `/suggestions` request is currently in flight. */
  isLoading: boolean;
  /** Dismisses the suggested priority value for the active ticket. */
  dismissPriority: (value: string) => void;
  /** Dismisses a suggested value for a type-specific `details` field on the active ticket. */
  dismissDetailField: (field: string, value: string) => void;
  /** Dismisses a suggested linked ticket relationship on the active ticket. */
  dismissLinkedTicket: (ticketId: string, linkType: LinkType) => void;
}

interface StoredSuggestionsState {
  ticketId: string;
  response: TicketSuggestionsResponse;
}

function isAbortError(error: unknown): boolean {
  return (
    typeof error === 'object' &&
    error !== null &&
    'name' in error &&
    (error as { name?: unknown }).name === 'AbortError'
  );
}

function extractLinkedPeerTicketId(
  link: TicketLinkRecord,
  currentTicketId: string,
): string | null {
  if (link.source_ticket_id === currentTicketId && link.target_ticket_id !== currentTicketId) {
    return link.target_ticket_id;
  }
  if (link.target_ticket_id === currentTicketId && link.source_ticket_id !== currentTicketId) {
    return link.source_ticket_id;
  }
  if (link.peer_ticket_id && link.peer_ticket_id !== currentTicketId) {
    return link.peer_ticket_id;
  }
  return null;
}

function extractExistingLinkedTicketIds(
  links: readonly TicketLinkRecord[],
  currentTicketId: string,
): string[] {
  const seen = new Set<string>();
  for (const link of links) {
    if (link.is_archived) {
      continue;
    }
    const peerId = extractLinkedPeerTicketId(link, currentTicketId);
    if (peerId) {
      seen.add(peerId);
    }
  }
  return Array.from(seen);
}

function buildRequestDetails(
  ticketDetails: Record<string, unknown> | null | undefined,
  detailsDraft: Record<string, DetailDraftValue>,
): Record<string, unknown> {
  const merged: Record<string, unknown> = {};
  if (ticketDetails && typeof ticketDetails === 'object' && !Array.isArray(ticketDetails)) {
    for (const [key, value] of Object.entries(ticketDetails)) {
      if (value !== null && value !== undefined && value !== '') {
        merged[key] = value;
      }
    }
  }
  for (const [key, rawValue] of Object.entries(detailsDraft)) {
    if (Array.isArray(rawValue)) {
      if (rawValue.length > 0) {
        merged[key] = rawValue;
      } else {
        delete merged[key];
      }
    } else {
      const trimmed = rawValue.trim();
      if (trimmed.length > 0) {
        merged[key] = trimmed;
      } else {
        delete merged[key];
      }
    }
  }
  return merged;
}

function getEffectiveAffectedService(
  ticketDetails: Record<string, unknown> | null | undefined,
  detailsDraft: Record<string, DetailDraftValue>,
): string {
  if (Object.prototype.hasOwnProperty.call(detailsDraft, 'affected_service')) {
    const val = detailsDraft.affected_service;
    return typeof val === 'string' ? val.trim() : '';
  }
  const persisted =
    ticketDetails && typeof ticketDetails === 'object' && !Array.isArray(ticketDetails)
      ? ticketDetails.affected_service
      : undefined;
  return typeof persisted === 'string' ? persisted.trim() : '';
}

/**
 * Evaluates Decision API triage suggestions for the active operator ticket detail view.
 *
 * Fetches immediately when opening a ticket, debounces same-ticket draft edits, aborts stale
 * requests via `AbortController`, caches server-reported `enabled: false` for the auth session,
 * and filters out already-applied, already-linked, or dismissed suggestions in real time.
 */
export function useTicketSuggestions({
  ticket,
  titleDraft,
  descriptionDraft,
  detailsDraft,
  links,
  readOnly = false,
  debounceMs = DEFAULT_DEBOUNCE_MS,
}: UseTicketSuggestionsParams): UseTicketSuggestionsResult {
  const [responseState, setResponseState] = useState<StoredSuggestionsState | null>(null);
  const [isLoading, setIsLoading] = useState(false);
  const [dismissedKeysByTicket, setDismissedKeysByTicket] = useState<
    Record<string, Record<string, true>>
  >({});

  const isMountedRef = useRef(true);
  const prevTicketIdRef = useRef<string | null>(null);
  const lastFetchedTicketIdRef = useRef<string | null>(null);
  const lastCompletedSignatureRef = useRef<string | null>(null);
  const requestSeqRef = useRef(0);
  const latestParamsRef = useRef({
    ticket,
    titleDraft,
    descriptionDraft,
    detailsDraft,
    links,
  });
  latestParamsRef.current = {
    ticket,
    titleDraft,
    descriptionDraft,
    detailsDraft,
    links,
  };

  useEffect(() => {
    isMountedRef.current = true;
    return () => {
      isMountedRef.current = false;
    };
  }, []);

  const ticketId = ticket?.id ?? null;
  const ticketType = ticket?.ticket_type ?? null;
  const trimmedTitle = titleDraft.trim();
  const trimmedDescription = descriptionDraft.trim();
  const affectedService = getEffectiveAffectedService(
    ticket?.details as Record<string, unknown> | undefined,
    detailsDraft,
  );
  const hasContent = trimmedTitle.length > 0 || trimmedDescription.length > 0;
  const effectiveDebounceMs = Math.max(0, debounceMs);

  const requestSignature =
    ticketId && ticketType && !readOnly && hasContent
      ? JSON.stringify([ticketId, ticketType, trimmedTitle, trimmedDescription, affectedService])
      : null;

  useEffect(() => {
    if (prevTicketIdRef.current !== ticketId) {
      prevTicketIdRef.current = ticketId;
      lastFetchedTicketIdRef.current = null;
      lastCompletedSignatureRef.current = null;
    }

    if (!ticketId || !requestSignature || decisionSuggestionsDisabled) {
      requestSeqRef.current += 1;
      lastCompletedSignatureRef.current = null;
      setIsLoading(false);
      setResponseState(null);
      if (!ticketId || readOnly) {
        lastFetchedTicketIdRef.current = null;
      }
      return;
    }

    if (lastFetchedTicketIdRef.current !== ticketId) {
      lastCompletedSignatureRef.current = null;
      setResponseState((prev) => (prev && prev.ticketId === ticketId ? prev : null));
    }

    if (lastCompletedSignatureRef.current === requestSignature) {
      setIsLoading(false);
      return;
    }

    let active = true;
    let timeoutId: ReturnType<typeof setTimeout> | null = null;
    let controller: AbortController | null = null;

    const executeFetch = async () => {
      if (!active || decisionSuggestionsDisabled) {
        return;
      }

      const {
        ticket: currentTicket,
        titleDraft: currentTitle,
        descriptionDraft: currentDescription,
        detailsDraft: currentDetailsDraft,
        links: currentLinks,
      } = latestParamsRef.current;

      if (!currentTicket || currentTicket.id !== ticketId) {
        return;
      }

      const seq = ++requestSeqRef.current;
      controller = new AbortController();
      lastFetchedTicketIdRef.current = ticketId;
      setIsLoading(true);

      const payload: TicketSuggestionsRequest = {
        ticket_type: currentTicket.ticket_type,
        title: currentTitle.trim(),
        description: currentDescription.trim(),
        priority: currentTicket.priority,
        details: buildRequestDetails(
          currentTicket.details as Record<string, unknown>,
          currentDetailsDraft,
        ),
        existing_linked_ticket_ids: extractExistingLinkedTicketIds(currentLinks, ticketId),
      };

      try {
        const response = await apiFetch<TicketSuggestionsResponse>(
          `/api/v1/tickets/${encodeURIComponent(ticketId)}/suggestions`,
          {
            method: 'POST',
            body: JSON.stringify(payload),
            signal: controller.signal,
          },
        );

        if (!active || controller.signal.aborted || seq !== requestSeqRef.current) {
          return;
        }

        if (!response.enabled) {
          decisionSuggestionsDisabled = true;
          lastCompletedSignatureRef.current = null;
          setResponseState(null);
          return;
        }

        lastCompletedSignatureRef.current = requestSignature;
        setResponseState({ ticketId, response });
      } catch (error) {
        if (
          !active ||
          controller.signal.aborted ||
          isAbortError(error) ||
          seq !== requestSeqRef.current
        ) {
          return;
        }
        // Transient network or HTTP 5xx failures are ignored silently without disabling the session cache.
      } finally {
        if (active && isMountedRef.current && seq === requestSeqRef.current) {
          setIsLoading(false);
        }
      }
    };

    const isInitialForTicket = lastFetchedTicketIdRef.current !== ticketId;
    if (isInitialForTicket || effectiveDebounceMs === 0) {
      void executeFetch();
    } else {
      setIsLoading(false);
      timeoutId = setTimeout(() => {
        void executeFetch();
      }, effectiveDebounceMs);
    }

    return () => {
      active = false;
      requestSeqRef.current += 1;
      if (timeoutId !== null) {
        clearTimeout(timeoutId);
      }
      controller?.abort();
    };
  }, [ticketId, readOnly, hasContent, requestSignature, effectiveDebounceMs]);

  const addDismissedKey = useCallback(
    (key: string) => {
      if (!ticketId) {
        return;
      }
      setDismissedKeysByTicket((prev) => {
        const existing = prev[ticketId];
        if (existing?.[key]) {
          return prev;
        }
        return {
          ...prev,
          [ticketId]: {
            ...existing,
            [key]: true,
          },
        };
      });
    },
    [ticketId],
  );

  const dismissPriority = useCallback(
    (value: string) => {
      addDismissedKey(`priority:${value}`);
    },
    [addDismissedKey],
  );

  const dismissDetailField = useCallback(
    (field: string, value: string) => {
      addDismissedKey(`detail:${field}:${value}`);
    },
    [addDismissedKey],
  );

  const dismissLinkedTicket = useCallback(
    (targetTicketId: string, linkType: LinkType) => {
      addDismissedKey(`link:${targetTicketId}:${linkType}`);
    },
    [addDismissedKey],
  );

  const { prioritySuggestion, detailSuggestions, linkedTicketSuggestions } = useMemo(() => {
    if (
      !ticket ||
      readOnly ||
      decisionSuggestionsDisabled ||
      !responseState ||
      responseState.ticketId !== ticket.id
    ) {
      return {
        prioritySuggestion: null,
        detailSuggestions: {},
        linkedTicketSuggestions: [],
      };
    }

    const dismissed = dismissedKeysByTicket[ticket.id] ?? {};
    const response = responseState.response;

    const rawPriority = response.priority ?? null;
    const nextPriority =
      rawPriority &&
      rawPriority.value !== ticket.priority &&
      !dismissed[`priority:${rawPriority.value}`]
        ? rawPriority
        : null;

    const nextDetailSuggestions: Record<string, FieldSuggestion> = {};
    const persistedDetails =
      ticket.details && typeof ticket.details === 'object' && !Array.isArray(ticket.details)
        ? (ticket.details as Record<string, unknown>)
        : {};
    for (const item of response.detail_fields ?? []) {
      const rawCurrent = persistedDetails[item.field];
      const currentVal = typeof rawCurrent === 'string' ? rawCurrent.trim() : '';
      if (currentVal === item.value) {
        continue;
      }
      if (dismissed[`detail:${item.field}:${item.value}`]) {
        continue;
      }
      nextDetailSuggestions[item.field] = {
        value: item.value,
        confidence: item.confidence,
      };
    }

    const linkedPeerIds = new Set(extractExistingLinkedTicketIds(links, ticket.id));
    const nextLinkedSuggestions = (response.linked_tickets ?? []).filter((item) => {
      if (item.ticket_id === ticket.id || linkedPeerIds.has(item.ticket_id)) {
        return false;
      }
      if (dismissed[`link:${item.ticket_id}:${item.link_type}`]) {
        return false;
      }
      return true;
    });

    return {
      prioritySuggestion: nextPriority,
      detailSuggestions: nextDetailSuggestions,
      linkedTicketSuggestions: nextLinkedSuggestions,
    };
  }, [dismissedKeysByTicket, links, readOnly, responseState, ticket]);

  return {
    prioritySuggestion,
    detailSuggestions,
    linkedTicketSuggestions,
    isLoading,
    dismissPriority,
    dismissDetailField,
    dismissLinkedTicket,
  };
}
