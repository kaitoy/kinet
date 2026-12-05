import { type FormEvent, useCallback, useEffect, useId, useState } from 'react';
import { apiFetch } from '../../shared/api';
import {
  PRIORITIES,
  TICKET_STATUSES,
  TICKET_TYPES,
  TICKET_TYPE_LABELS,
  type Priority,
  type TicketCommentRecord,
  type TicketLinkRecord,
  type TicketRecord,
  type TicketType,
  type UserRecord,
} from '../../shared/types';
import { ALL_TICKET_STATUSES, formatRelativeTime, formatSnakeLabel } from '../ticketFieldMeta';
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

const PAGE_SIZE = 25;

export function ArchiveSearchView({
  operators,
  usersById,
  currentUserId = '',
  onTicketReopened,
  onBackToActive,
}: ArchiveSearchViewProps) {
  const idPrefix = useId();
  const [queryText, setQueryText] = useState('');
  const [ticketType, setTicketType] = useState<TicketType | ''>('');
  const [status, setStatus] = useState('');
  const [priority, setPriority] = useState<Priority | ''>('');
  const [assigneeId, setAssigneeId] = useState('');
  const [includeArchived, setIncludeArchived] = useState(true);
  const [offset, setOffset] = useState(0);

  const [results, setResults] = useState<TicketRecord[]>([]);
  const [total, setTotal] = useState(0);
  const [searchLoading, setSearchLoading] = useState(false);
  const [searchError, setSearchError] = useState<string | null>(null);

  const [selectedDetail, setSelectedDetail] = useState<TicketDetailResponse | null>(null);
  const [detailLoading, setDetailLoading] = useState(false);
  const [detailError, setDetailError] = useState<string | null>(null);

  const runSearch = useCallback(
    async (targetOffset: number) => {
      setSearchLoading(true);
      setSearchError(null);
      try {
        const params = new URLSearchParams();
        if (queryText.trim()) {
          params.set('q', queryText.trim());
        }
        if (ticketType) {
          params.set('ticket_type', ticketType);
        }
        if (status) {
          params.set('status', status);
        }
        if (priority) {
          params.set('priority', priority);
        }
        if (assigneeId) {
          params.set('assignee_id', assigneeId);
        }
        params.set('include_archived', includeArchived ? 'true' : 'false');
        params.set('limit', String(PAGE_SIZE));
        params.set('offset', String(targetOffset));

        const data = await apiFetch<TicketSearchResponse>(
          `/api/v1/tickets/search?${params.toString()}`,
        );
        setResults(data.items);
        setTotal(data.total);
        setOffset(data.offset);
      } catch (error) {
        setSearchError(error instanceof Error ? error.message : 'Archive search failed.');
      } finally {
        setSearchLoading(false);
      }
    },
    [assigneeId, includeArchived, priority, queryText, status, ticketType],
  );

  useEffect(() => {
    void runSearch(0);
    // Initial load when opening Archive Search.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  async function handleSelectRow(ticketId: string) {
    setDetailLoading(true);
    setDetailError(null);
    try {
      const detail = await apiFetch<TicketDetailResponse>(`/api/v1/tickets/${ticketId}`);
      setSelectedDetail(detail);
    } catch (error) {
      setDetailError(error instanceof Error ? error.message : 'Unable to load ticket details.');
    } finally {
      setDetailLoading(false);
    }
  }

  async function handleReopenSelected() {
    if (!selectedDetail) {
      return;
    }
    const reopened = await apiFetch<TicketRecord>(
      `/api/v1/tickets/${selectedDetail.ticket.id}/reopen`,
      { method: 'POST' },
    );
    onTicketReopened(reopened);
  }

  function handleSearchSubmit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    void runSearch(0);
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
              value={queryText}
              onChange={(event) => setQueryText(event.target.value)}
            />
          </div>

          <div className="ops-field">
            <label htmlFor={`${idPrefix}-type`} className="ops-field-label">
              Type
            </label>
            <select
              id={`${idPrefix}-type`}
              className="ops-input ops-input-compact"
              value={ticketType}
              onChange={(event) => {
                const nextType = event.target.value as TicketType | '';
                setTicketType(nextType);
                if (
                  nextType &&
                  status &&
                  !(TICKET_STATUSES[nextType] as readonly string[]).includes(status)
                ) {
                  setStatus('');
                }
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
              value={status}
              onChange={(event) => setStatus(event.target.value)}
            >
              <option value="">All statuses</option>
              {(ticketType ? TICKET_STATUSES[ticketType] : ALL_TICKET_STATUSES).map((s) => (
                <option key={s} value={s}>
                  {formatSnakeLabel(s)}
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
              value={priority}
              onChange={(event) => setPriority(event.target.value as Priority | '')}
            >
              <option value="">All priorities</option>
              {PRIORITIES.map((p) => (
                <option key={p} value={p}>
                  {formatSnakeLabel(p)}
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
              value={assigneeId}
              onChange={(event) => setAssigneeId(event.target.value)}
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
              checked={includeArchived}
              onChange={(event) => setIncludeArchived(event.target.checked)}
            />
            <span>Include archived</span>
          </label>

          <button type="submit" className="btn btn-primary ops-btn-compact" disabled={searchLoading}>
            {searchLoading ? 'Searching...' : 'Search Archive'}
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
                onClick={() => void runSearch(Math.max(0, offset - PAGE_SIZE))}
              >
                Previous
              </button>
              <button
                type="button"
                className="btn btn-secondary ops-btn-compact"
                disabled={!hasNext || searchLoading}
                onClick={() => void runSearch(offset + PAGE_SIZE)}
              >
                Next
              </button>
            </div>
          </div>

          <div className="ops-archive-results">
            {searchLoading && results.length === 0 ? (
              <div className="ops-empty-state">
                <progress aria-label="Searching archive" />
                <p>Searching server history...</p>
              </div>
            ) : results.length === 0 ? (
              <div className="ops-empty-state">
                <p>No tickets matched your archive query.</p>
              </div>
            ) : (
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
                          <span className={`ops-badge ops-badge-type ops-type-${item.ticket_type}`}>
                            {TICKET_TYPE_LABELS[item.ticket_type]}
                          </span>
                          {item.is_archived && (
                            <span className="ops-badge ops-badge-archived">Archived</span>
                          )}
                        </div>
                        <div className="ops-row-title">{item.title}</div>
                        <div className="ops-row-meta">
                          <span className="ops-status-pill">{formatSnakeLabel(item.status)}</span>
                          <span>{item.priority}</span>
                          <span>{formatRelativeTime(item.updated_at)}</span>
                        </div>
                      </button>
                    </li>
                  );
                })}
              </ul>
            )}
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
            isLoading={detailLoading}
            onReopen={handleReopenSelected}
          />
        </div>
      </div>
    </section>
  );
}
