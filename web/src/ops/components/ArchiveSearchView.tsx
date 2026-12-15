import { type FormEvent, useCallback, useEffect, useId, useRef, useState } from 'react';
import {
  PriorityBadge,
  StatusPill,
  TicketTypeBadge,
  useDelayedPending,
} from '../../shared/DesignPrimitives';
import { apiFetch } from '../../shared/api';
import {
  getAllStatusOptions,
  getPriorityOptions,
  getStatusOptions,
} from '../../shared/ticketSchema';
import {
  TICKET_TYPES,
  TICKET_TYPE_LABELS,
  type Priority,
  type TicketCommentRecord,
  type TicketLinkRecord,
  type TicketRecord,
  type TicketType,
  type UserRecord,
} from '../../shared/types';
import { useOpsTicketSchema } from '../TicketSchemaContext';
import { formatRelativeTime, formatTimestamp } from '../ticketFieldMeta';
import { TicketDetail } from './TicketDetail';

export interface TicketSearchResponse {
  items: TicketRecord[];
  total: number;
  limit: number;
  offset: number;
}

export interface TicketDetailResponse {
  ticket: TicketRecord;
  comments: TicketCommentRecord[];
  links: TicketLinkRecord[];
}

export interface ArchiveSearchViewProps {
  operators: UserRecord[];
  usersById: Map<string, UserRecord>;
  currentUserId?: string;
  onTicketReopened: (ticket: TicketRecord) => void;
  onBackToActive?: () => void;
}

interface ArchiveSearchFilters {
  q: string;
  ticketType: TicketType | '';
  status: string;
  priority: Priority | '';
  assigneeId: string;
  includeArchived: boolean;
}

const INITIAL_FILTERS: ArchiveSearchFilters = {
  q: '',
  ticketType: '',
  status: '',
  priority: '',
  assigneeId: '',
  includeArchived: true,
};

const PAGE_SIZE = 25;

function isAbortError(error: unknown): boolean {
  return error instanceof Error && error.name === 'AbortError';
}

export function ArchiveSearchView({
  operators,
  usersById,
  currentUserId = '',
  onTicketReopened,
  onBackToActive,
}: ArchiveSearchViewProps) {
  const idPrefix = useId();
  const schema = useOpsTicketSchema();
  const [draftFilters, setDraftFilters] = useState<ArchiveSearchFilters>(INITIAL_FILTERS);
  const [submittedFilters, setSubmittedFilters] = useState<ArchiveSearchFilters>(INITIAL_FILTERS);
  const [offset, setOffset] = useState(0);

  const [results, setResults] = useState<TicketRecord[]>([]);
  const [total, setTotal] = useState(0);
  const [searchLoading, setSearchLoading] = useState(false);
  const [searchError, setSearchError] = useState<string | null>(null);

  const [selectedDetail, setSelectedDetail] = useState<TicketDetailResponse | null>(null);
  const [detailLoading, setDetailLoading] = useState(false);
  const [detailError, setDetailError] = useState<string | null>(null);
  const showSearchLoading = useDelayedPending(searchLoading && results.length === 0);
  const showDetailLoading = useDelayedPending(detailLoading);

  const searchAbortRef = useRef<AbortController | null>(null);
  const searchSeqRef = useRef(0);
  const detailAbortRef = useRef<AbortController | null>(null);
  const detailSeqRef = useRef(0);

  const runSearch = useCallback(
    async (filters: ArchiveSearchFilters, targetOffset: number) => {
      searchAbortRef.current?.abort();
      const controller = new AbortController();
      searchAbortRef.current = controller;
      const requestSeq = ++searchSeqRef.current;

      setSearchLoading(true);
      setSearchError(null);
      try {
        const params = new URLSearchParams();
        if (filters.q.trim()) {
          params.set('q', filters.q.trim());
        }
        if (filters.ticketType) {
          params.set('ticket_type', filters.ticketType);
        }
        if (filters.status) {
          params.set('status', filters.status);
        }
        if (filters.priority) {
          params.set('priority', filters.priority);
        }
        if (filters.assigneeId) {
          params.set('assignee_id', filters.assigneeId);
        }
        params.set('include_archived', filters.includeArchived ? 'true' : 'false');
        params.set('limit', String(PAGE_SIZE));
        params.set('offset', String(targetOffset));

        const data = await apiFetch<TicketSearchResponse>(
          `/api/v1/tickets/search?${params.toString()}`,
          { signal: controller.signal },
        );
        if (controller.signal.aborted || requestSeq !== searchSeqRef.current) {
          return;
        }
        setResults(data.items);
        setTotal(data.total);
        setOffset(data.offset);
      } catch (error) {
        if (controller.signal.aborted || requestSeq !== searchSeqRef.current || isAbortError(error)) {
          return;
        }
        setSearchError(error instanceof Error ? error.message : 'Archive search failed.');
      } finally {
        if (!controller.signal.aborted && requestSeq === searchSeqRef.current) {
          setSearchLoading(false);
        }
      }
    },
    [],
  );

  useEffect(() => {
    void runSearch(INITIAL_FILTERS, 0);
    return () => {
      searchAbortRef.current?.abort();
      detailAbortRef.current?.abort();
    };
  }, [runSearch]);

  async function handleSelectRow(ticketId: string) {
    detailAbortRef.current?.abort();
    const controller = new AbortController();
    detailAbortRef.current = controller;
    const requestSeq = ++detailSeqRef.current;

    setDetailLoading(true);
    setDetailError(null);
    try {
      const detail = await apiFetch<TicketDetailResponse>(
        `/api/v1/tickets/${encodeURIComponent(ticketId)}`,
        {
          signal: controller.signal,
        },
      );
      if (controller.signal.aborted || requestSeq !== detailSeqRef.current) {
        return;
      }
      setSelectedDetail(detail);
    } catch (error) {
      if (controller.signal.aborted || requestSeq !== detailSeqRef.current || isAbortError(error)) {
        return;
      }
      setDetailError(error instanceof Error ? error.message : 'Unable to load ticket details.');
    } finally {
      if (!controller.signal.aborted && requestSeq === detailSeqRef.current) {
        setDetailLoading(false);
      }
    }
  }

  async function handleReopenSelected() {
    if (!selectedDetail) {
      return;
    }
    const reopened = await apiFetch<TicketRecord>(
      `/api/v1/tickets/${encodeURIComponent(selectedDetail.ticket.id)}/reopen`,
      { method: 'POST' },
    );
    onTicketReopened(reopened);
  }

  function handleSearchSubmit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    const nextSubmitted = { ...draftFilters };
    setSubmittedFilters(nextSubmitted);
    void runSearch(nextSubmitted, 0);
  }

  const startNum = total === 0 ? 0 : offset + 1;
  const endNum = Math.min(total, offset + results.length);
  const hasPrev = offset > 0;
  const hasNext = offset + PAGE_SIZE < total;

  return (
    <section className="ops-archive-view" aria-label="Archive search">
      <div className="ops-archive-toolbar">
        <div className="ops-archive-heading-row">
          <h2>Archive &amp; Full History Search</h2>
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

        <form onSubmit={handleSearchSubmit} className="ops-archive-form">
          <div className="ops-field">
            <label htmlFor={`${idPrefix}-q`} className="ops-field-label">
              Keyword
            </label>
            <input
              id={`${idPrefix}-q`}
              type="search"
              className="ops-input ops-input-compact"
              placeholder="Ticket key, title, or description..."
              value={draftFilters.q}
              onChange={(event) =>
                setDraftFilters((prev) => ({ ...prev, q: event.target.value }))
              }
            />
          </div>

          <div className="ops-field">
            <label htmlFor={`${idPrefix}-type`} className="ops-field-label">
              Type
            </label>
            <select
              id={`${idPrefix}-type`}
              className="ops-input ops-input-compact"
              value={draftFilters.ticketType}
              onChange={(event) => {
                const nextType = event.target.value as TicketType | '';
                setDraftFilters((prev) => {
                  const compatibleStatus =
                    !nextType ||
                    !prev.status ||
                    getStatusOptions(schema, nextType, { includeInactive: true }).some(
                      (o) => o.option_key === prev.status,
                    )
                      ? prev.status
                      : '';
                  return {
                    ...prev,
                    ticketType: nextType,
                    status: compatibleStatus,
                  };
                });
              }}
            >
              <option value="">All types</option>
              {TICKET_TYPES.map((type) => (
                <option key={type} value={type}>
                  {TICKET_TYPE_LABELS[type]}
                </option>
              ))}
            </select>
          </div>

          <div className="ops-field">
            <label htmlFor={`${idPrefix}-status`} className="ops-field-label">
              Status
            </label>
            <select
              id={`${idPrefix}-status`}
              className="ops-input ops-input-compact"
              value={draftFilters.status}
              onChange={(event) =>
                setDraftFilters((prev) => ({ ...prev, status: event.target.value }))
              }
            >
              <option value="">All statuses</option>
              {(draftFilters.ticketType
                ? getStatusOptions(schema, draftFilters.ticketType, { includeInactive: true })
                : getAllStatusOptions(schema, { includeInactive: true })
              ).map((s) => (
                <option key={s.option_key} value={s.option_key}>
                  {s.is_active ? s.label : `${s.label} (Inactive)`}
                </option>
              ))}
            </select>
          </div>

          <div className="ops-field">
            <label htmlFor={`${idPrefix}-priority`} className="ops-field-label">
              Priority
            </label>
            <select
              id={`${idPrefix}-priority`}
              className="ops-input ops-input-compact"
              value={draftFilters.priority}
              onChange={(event) =>
                setDraftFilters((prev) => ({
                  ...prev,
                  priority: event.target.value as Priority | '',
                }))
              }
            >
              <option value="">All priorities</option>
              {getPriorityOptions(schema, { includeInactive: true }).map((p) => (
                <option key={p.id} value={p.option_key}>
                  {p.is_active ? p.label : `${p.label} (Inactive)`}
                </option>
              ))}
            </select>
          </div>

          <div className="ops-field">
            <label htmlFor={`${idPrefix}-assignee`} className="ops-field-label">
              Assignee
            </label>
            <select
              id={`${idPrefix}-assignee`}
              className="ops-input ops-input-compact"
              value={draftFilters.assigneeId}
              onChange={(event) =>
                setDraftFilters((prev) => ({ ...prev, assigneeId: event.target.value }))
              }
            >
              <option value="">Anyone</option>
              {operators.map((op) => (
                <option key={op.id} value={op.id}>
                  {op.display_name}
                </option>
              ))}
            </select>
          </div>

          <label className="ops-checkbox-row">
            <input
              type="checkbox"
              checked={draftFilters.includeArchived}
              onChange={(event) =>
                setDraftFilters((prev) => ({ ...prev, includeArchived: event.target.checked }))
              }
            />
            <span>Include archived</span>
          </label>

          <button type="submit" className="btn btn-primary ops-btn-compact" aria-busy={searchLoading}>
            Search Archive
          </button>
        </form>
      </div>

      {searchError && (
        <div role="alert" className="form-alert">
          {searchError}
        </div>
      )}

      <div className="ops-split-pane">
        <div className="ops-list-pane">
          <div className="ops-list-summary">
            <span>
              Showing {startNum}–{endNum} of {total}
            </span>
            <div className="ops-inline-actions">
              <button
                type="button"
                className="btn btn-secondary ops-btn-compact"
                disabled={!hasPrev || searchLoading}
                onClick={() => void runSearch(submittedFilters, Math.max(0, offset - PAGE_SIZE))}
              >
                Previous
              </button>
              <button
                type="button"
                className="btn btn-secondary ops-btn-compact"
                disabled={!hasNext || searchLoading}
                onClick={() => void runSearch(submittedFilters, offset + PAGE_SIZE)}
              >
                Next
              </button>
            </div>
          </div>

          <div className="ops-archive-results">
            {showSearchLoading ? (
              <div className="ops-empty-state">
                <progress aria-label="Searching archive" />
                <p>Searching server history...</p>
              </div>
            ) : !searchLoading && results.length === 0 ? (
              <div className="ops-empty-state">
                <p>No tickets matched your archive query.</p>
              </div>
            ) : results.length > 0 ? (
              <ul className="ops-archive-list">
                {results.map((item) => {
                  const isSelected = selectedDetail?.ticket.id === item.id;
                  return (
                    <li key={item.id}>
                      <button
                        type="button"
                        className={`ops-ticket-row-btn${isSelected ? ' is-selected' : ''}`}
                        aria-pressed={isSelected}
                        onClick={() => void handleSelectRow(item.id)}
                      >
                        <div className="ops-row-top">
                          <span className="ops-ticket-key">{item.ticket_key}</span>
                          <TicketTypeBadge ticketType={item.ticket_type} />
                          <PriorityBadge schema={schema} priority={item.priority} />
                          {item.is_archived && (
                            <span className="ops-badge ops-badge-archived">Archived</span>
                          )}
                        </div>
                        <div className="ops-row-title">{item.title}</div>
                        <div className="ops-row-meta">
                          <StatusPill
                            schema={schema}
                            ticketType={item.ticket_type}
                            status={item.status}
                          />
                          <time
                            className="ops-row-updated"
                            dateTime={item.updated_at}
                            title={formatTimestamp(item.updated_at)}
                          >
                            {formatRelativeTime(item.updated_at)}
                          </time>
                        </div>
                      </button>
                    </li>
                  );
                })}
              </ul>
            ) : null}
          </div>
        </div>

        <div className="ops-archive-detail-col">
          {detailError && (
            <div role="alert" className="form-alert">
              {detailError}
            </div>
          )}
          <TicketDetail
            ticket={selectedDetail?.ticket ?? null}
            comments={selectedDetail?.comments ?? []}
            links={selectedDetail?.links ?? []}
            currentUserId={currentUserId}
            operators={operators}
            usersById={usersById}
            readOnly={true}
            isLoading={showDetailLoading}
            onReopen={handleReopenSelected}
          />
        </div>
      </div>
    </section>
  );
}
