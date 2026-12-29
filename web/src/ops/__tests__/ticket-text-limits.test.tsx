import { PowerSyncContext } from '@powersync/react';
import type { CommonPowerSyncDatabase } from '@powersync/web';
import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { DEFAULT_TICKET_SCHEMA } from '../../shared/ticketSchema';
import {
  MAX_COMMENT_BODY_CHARS,
  MAX_DETAIL_TEXTAREA_CHARS,
  MAX_DETAIL_TEXT_CHARS,
  MAX_TICKET_DESCRIPTION_CHARS,
  MAX_TICKET_TITLE_CHARS,
} from '../../shared/ticketTextLimits';
import type {
  TicketCommentRecord,
  TicketFieldDefinition,
  TicketRecord,
  TicketSchemaBundle,
  UserRecord,
} from '../../shared/types';
import { TicketSchemaProvider } from '../TicketSchemaContext';
import { CreateTicketModal } from '../components/CreateTicketModal';
import { TicketDetail } from '../components/TicketDetail';
import { TicketList } from '../components/TicketList';
import {
  addCommentOptimistic,
  createTicketOptimistic,
  editCommentOptimistic,
  updateTicketOptimistic,
} from '../sync/mutations';

const operator: UserRecord = {
  id: '01950000-0000-7000-8000-000000000010',
  display_name: 'Ops Alice',
  email: 'ops-alice@kinet.local',
  role: 'operator',
  is_active: true,
  avatar_style: 'emblem',
  updated_at: '2026-12-05T08:00:00Z',
};

function makeMockDb() {
  const execute = vi.fn(async () => ({
    rowsAffected: 1,
    insertId: undefined,
    rows: { _array: [], length: 0, item: () => undefined },
  }));
  return {
    db: { execute } as unknown as CommonPowerSyncDatabase,
    execute,
  };
}

function makeChangeRequestTicket(
  overrides: Partial<TicketRecord<'change_request'>> = {},
): TicketRecord<'change_request'> {
  return {
    id: '01950000-0000-7000-8000-000000000201',
    ticket_key: 'CHG-12',
    ticket_type: 'change_request',
    title: 'Upgrade gateway proxy',
    description: 'Standard rolling upgrade',
    status: 'draft',
    priority: 'medium',
    requester_id: operator.id,
    requester_email: operator.email,
    requester_name: operator.display_name,
    assignee_id: operator.id,
    assignee_group_id: null,
    details: {
      change_type: 'normal',
      risk_level: 'low',
      rollback_plan: 'Helm rollback',
    },
    version: 1,
    is_archived: false,
    created_at: '2026-12-05T07:00:00Z',
    updated_at: '2026-12-05T08:00:00Z',
    closed_at: null,
    ...overrides,
  };
}

function makeIncidentTicket(
  overrides: Partial<TicketRecord<'incident'>> = {},
): TicketRecord<'incident'> {
  return {
    id: '01950000-0000-7000-8000-000000000101',
    ticket_key: 'INC-42',
    ticket_type: 'incident',
    title: 'Checkout API 502 spike',
    description: 'Elevated 502 responses',
    status: 'in_progress',
    priority: 'urgent',
    requester_id: operator.id,
    requester_email: operator.email,
    requester_name: operator.display_name,
    assignee_id: operator.id,
    assignee_group_id: null,
    details: { severity: 'sev1', impact: 'Checkout failures' },
    version: 3,
    is_archived: false,
    created_at: '2026-12-05T07:00:00Z',
    updated_at: '2026-12-05T08:30:00Z',
    closed_at: null,
    ...overrides,
  };
}

function makeMultiTextareaSchema(): TicketSchemaBundle {
  const extraFields: TicketFieldDefinition[] = [1, 2, 3, 4, 5].map((n) => ({
    id: `fld-note-${n}`,
    field_key: `note_${n}`,
    label: `Note ${n}`,
    scope: 'incident',
    field_kind: 'textarea',
    storage_kind: 'detail',
    is_system: false,
    is_required: false,
    default_value: null,
    placeholder: null,
    display_order: 20 + n,
    requester_visible: false,
    is_active: true,
    options: [],
  }));
  return {
    fields: [...DEFAULT_TICKET_SCHEMA.fields, ...extraFields],
  };
}

describe('Workbench ticket text limits', () => {
  afterEach(() => {
    cleanup();
    window.localStorage.clear();
  });

  describe('local SQLite mutation guards', () => {
    it('blocks oversized ticket fields in createTicketOptimistic without executing SQL', async () => {
      const { db, execute } = makeMockDb();

      await expect(
        createTicketOptimistic(db, {
          ticket_type: 'incident',
          title: 'a'.repeat(MAX_TICKET_TITLE_CHARS + 1),
          requester_id: operator.id,
        }),
      ).rejects.toThrow(/500/);

      await expect(
        createTicketOptimistic(db, {
          ticket_type: 'incident',
          title: 'Valid title',
          description: 'a'.repeat(MAX_TICKET_DESCRIPTION_CHARS + 1),
          requester_id: operator.id,
        }),
      ).rejects.toThrow(/50,000/);

      await expect(
        createTicketOptimistic(db, {
          ticket_type: 'incident',
          title: 'Valid title',
          requester_id: operator.id,
          details: { impact: 'a'.repeat(MAX_DETAIL_TEXT_CHARS + 1) },
        }),
      ).rejects.toThrow(/500/);

      await expect(
        createTicketOptimistic(db, {
          ticket_type: 'change_request',
          title: 'Valid title',
          requester_id: operator.id,
          details: { rollback_plan: 'a'.repeat(MAX_DETAIL_TEXTAREA_CHARS + 1) },
        }),
      ).rejects.toThrow(/4,000/);

      const bigSchema = makeMultiTextareaSchema();
      await expect(
        createTicketOptimistic(
          db,
          {
            ticket_type: 'incident',
            title: 'Valid title',
            requester_id: operator.id,
            details: {
              note_1: '🔥'.repeat(4000),
              note_2: '🔥'.repeat(4000),
              note_3: '🔥'.repeat(4000),
              note_4: '🔥'.repeat(4000),
              note_5: '🔥'.repeat(4000),
            } as unknown as TicketRecord<'incident'>['details'],
          },
          bigSchema,
        ),
      ).rejects.toThrow(/65,536/);

      expect(execute).not.toHaveBeenCalled();

      // Exact Unicode emoji boundaries succeed.
      await createTicketOptimistic(db, {
        ticket_type: 'change_request',
        title: '🔥'.repeat(MAX_TICKET_TITLE_CHARS),
        description: '🔥'.repeat(MAX_TICKET_DESCRIPTION_CHARS),
        requester_id: operator.id,
        details: { rollback_plan: '🔥'.repeat(MAX_DETAIL_TEXTAREA_CHARS) },
      });
      expect(execute).toHaveBeenCalledTimes(1);
    });

    it('blocks oversized updates in updateTicketOptimistic and comment mutations without executing SQL', async () => {
      const { db, execute } = makeMockDb();

      await expect(
        updateTicketOptimistic(db, '01950000-0000-7000-8000-000000000101', {
          title: 'a'.repeat(MAX_TICKET_TITLE_CHARS + 1),
        }),
      ).rejects.toThrow(/500/);

      await expect(
        updateTicketOptimistic(db, '01950000-0000-7000-8000-000000000101', {
          description: 'a'.repeat(MAX_TICKET_DESCRIPTION_CHARS + 1),
        }),
      ).rejects.toThrow(/50,000/);

      await expect(
        updateTicketOptimistic(db, '01950000-0000-7000-8000-000000000101', {
          details: { impact: 'a'.repeat(MAX_DETAIL_TEXT_CHARS + 1) },
        }),
      ).rejects.toThrow(/500/);

      await expect(
        updateTicketOptimistic(db, '01950000-0000-7000-8000-000000000101', {
          details: { rollback_plan: 'a'.repeat(MAX_DETAIL_TEXTAREA_CHARS + 1) },
        }),
      ).rejects.toThrow(/4,000/);

      await expect(
        addCommentOptimistic(db, {
          ticket_id: '01950000-0000-7000-8000-000000000101',
          author_id: operator.id,
          visibility: 'internal',
          body: 'a'.repeat(MAX_COMMENT_BODY_CHARS + 1),
        }),
      ).rejects.toThrow(/20,000/);

      await expect(
        editCommentOptimistic(
          db,
          '01950000-0000-7000-8000-000000000301',
          'a'.repeat(MAX_COMMENT_BODY_CHARS + 1),
        ),
      ).rejects.toThrow(/20,000/);

      expect(execute).not.toHaveBeenCalled();

      // Exact emoji comment boundary succeeds.
      await addCommentOptimistic(db, {
        ticket_id: '01950000-0000-7000-8000-000000000101',
        author_id: operator.id,
        visibility: 'public',
        body: '🔥'.repeat(MAX_COMMENT_BODY_CHARS),
      });
      expect(execute).toHaveBeenCalledTimes(1);
    });
  });

  describe('CreateTicketModal validation', () => {
    it('rejects over-limit title, description, and textarea detail while preserving input until trimmed', async () => {
      const { db, execute } = makeMockDb();
      const onClose = vi.fn();

      render(
        <PowerSyncContext.Provider value={db}>
          <CreateTicketModal
            open={true}
            onClose={onClose}
            initialTicketType="change_request"
            users={[operator]}
            operators={[operator]}
            currentUserId={operator.id}
          />
        </PowerSyncContext.Provider>,
      );

      const titleInput = screen.getByLabelText(/^title/i) as HTMLInputElement;
      const descriptionInput = screen.getByLabelText(/^description/i) as HTMLTextAreaElement;
      const rollbackInput = screen.getByLabelText(/rollback plan/i) as HTMLTextAreaElement;
      const submitBtn = screen.getByRole('button', { name: /create ticket/i });

      // 1. Title over 500 chars
      const longTitle = 'T'.repeat(MAX_TICKET_TITLE_CHARS + 1);
      fireEvent.change(titleInput, { target: { value: longTitle } });
      expect(titleInput.getAttribute('aria-invalid')).toBe('true');
      fireEvent.click(submitBtn);
      expect((await screen.findByRole('alert')).textContent).toContain('500');
      expect(titleInput.value).toBe(longTitle);
      expect(execute).not.toHaveBeenCalled();
      expect(onClose).not.toHaveBeenCalled();

      // Fix title, exceed description
      fireEvent.change(titleInput, { target: { value: 'Deploy v2.1' } });
      const longDescription = 'D'.repeat(MAX_TICKET_DESCRIPTION_CHARS + 1);
      fireEvent.change(descriptionInput, { target: { value: longDescription } });
      expect(descriptionInput.getAttribute('aria-invalid')).toBe('true');
      fireEvent.click(submitBtn);
      expect((await screen.findByRole('alert')).textContent).toContain('50,000');
      expect(descriptionInput.value).toBe(longDescription);
      expect(execute).not.toHaveBeenCalled();

      // Fix description, paste 6,000-char stack trace into textarea detail field
      fireEvent.change(descriptionInput, { target: { value: 'Rolling deploy' } });
      const stackTrace = 'S'.repeat(6_000);
      fireEvent.change(rollbackInput, { target: { value: stackTrace } });
      expect(rollbackInput.getAttribute('aria-invalid')).toBe('true');
      fireEvent.click(submitBtn);
      expect((await screen.findByRole('alert')).textContent).toContain('4,000');
      expect(rollbackInput.value).toBe(stackTrace);
      expect(execute).not.toHaveBeenCalled();

      // Trim stack trace to 4,000 chars -> succeeds!
      fireEvent.change(rollbackInput, { target: { value: 'S'.repeat(MAX_DETAIL_TEXTAREA_CHARS) } });
      fireEvent.click(submitBtn);
      await waitFor(() => expect(execute).toHaveBeenCalledTimes(1));
      expect(onClose).toHaveBeenCalledTimes(1);
    });
  });

  describe('TicketDetail validation', () => {
    it('blocks over-limit title, description, textarea detail, new comment, and edited comment while preserving edits', async () => {
      const { db, execute } = makeMockDb();
      const ticket = makeChangeRequestTicket();
      const comment: TicketCommentRecord = {
        id: '01950000-0000-7000-8000-000000000301',
        ticket_id: ticket.id,
        author_id: operator.id,
        author_display_name: operator.display_name,
        visibility: 'internal',
        body: 'Initial note',
        is_archived: false,
        created_at: '2026-12-05T08:10:00Z',
        updated_at: '2026-12-05T08:10:00Z',
      };

      render(
        <PowerSyncContext.Provider value={db}>
          <TicketDetail
            ticket={ticket}
            comments={[comment]}
            links={[]}
            currentUserId={operator.id}
            operators={[operator]}
            usersById={new Map([[operator.id, operator]])}
          />
        </PowerSyncContext.Provider>,
      );

      // 1. Title > 500
      const titleInput = screen.getByLabelText(/ticket title/i) as HTMLInputElement;
      const longTitle = 'A'.repeat(MAX_TICKET_TITLE_CHARS + 5);
      fireEvent.change(titleInput, { target: { value: longTitle } });
      expect(titleInput.getAttribute('aria-invalid')).toBe('true');
      fireEvent.click(screen.getByRole('button', { name: /save title/i }));
      expect((await screen.findByRole('alert')).textContent).toContain('500');
      expect(titleInput.value).toBe(longTitle);
      expect(execute).not.toHaveBeenCalled();

      // 2. Description > 50,000
      const descInput = screen.getByLabelText(/^description$/i) as HTMLTextAreaElement;
      const longDesc = 'B'.repeat(MAX_TICKET_DESCRIPTION_CHARS + 1);
      fireEvent.change(descInput, { target: { value: longDesc } });
      expect(descInput.getAttribute('aria-invalid')).toBe('true');
      fireEvent.click(screen.getByRole('button', { name: /save description/i }));
      expect((await screen.findByRole('alert')).textContent).toContain('50,000');
      expect(descInput.value).toBe(longDesc);
      expect(execute).not.toHaveBeenCalled();

      // 3. Textarea detail field with 6,000-char stack trace
      const rollbackInput = screen.getByLabelText(/rollback plan/i) as HTMLTextAreaElement;
      const stackTrace = 'E'.repeat(6_000);
      fireEvent.change(rollbackInput, { target: { value: stackTrace } });
      expect(rollbackInput.getAttribute('aria-invalid')).toBe('true');
      fireEvent.click(screen.getByRole('button', { name: /save details/i }));
      const alertsAfterDetails = screen.getAllByRole('alert');
      expect(alertsAfterDetails.some((el) => el.textContent?.includes('4,000'))).toBe(true);
      expect(rollbackInput.value).toBe(stackTrace);
      expect(execute).not.toHaveBeenCalled();

      // 4. New comment > 20,000
      const newCommentInput = screen.getByLabelText(/new comment/i) as HTMLTextAreaElement;
      const longComment = 'C'.repeat(MAX_COMMENT_BODY_CHARS + 1);
      fireEvent.change(newCommentInput, { target: { value: longComment } });
      expect(newCommentInput.getAttribute('aria-invalid')).toBe('true');
      fireEvent.click(screen.getByRole('button', { name: /post comment/i }));
      expect(
        screen.getAllByRole('alert').some((el) => el.textContent?.includes('20,000')),
      ).toBe(true);
      expect(newCommentInput.value).toBe(longComment);
      expect(execute).not.toHaveBeenCalled();

      // 5. Edit existing comment > 20,000
      fireEvent.click(screen.getByRole('button', { name: /^edit$/i }));
      const editCommentInput = screen.getByLabelText(/edit comment body/i) as HTMLTextAreaElement;
      fireEvent.change(editCommentInput, { target: { value: longComment } });
      expect(editCommentInput.getAttribute('aria-invalid')).toBe('true');
      const editForm = editCommentInput.closest('form')!;
      fireEvent.click(within(editForm).getByRole('button', { name: /^save$/i }));
      expect(
        screen.getAllByRole('alert').some((el) => el.textContent?.includes('20,000')),
      ).toBe(true);
      expect(editCommentInput.value).toBe(longComment);
      expect(execute).not.toHaveBeenCalled();

      // Trimming textarea detail to 4,000 chars allows saving cleanly.
      fireEvent.change(rollbackInput, { target: { value: 'E'.repeat(MAX_DETAIL_TEXTAREA_CHARS) } });
      fireEvent.click(screen.getByRole('button', { name: /save details/i }));
      await waitFor(() => expect(execute).toHaveBeenCalledTimes(1));
    });

    it('rejects saving details when combined UTF-8 JSON exceeds 65,536 bytes', async () => {
      const { db, execute } = makeMockDb();
      const bigSchema = makeMultiTextareaSchema();
      const ticket = makeIncidentTicket({
        details: {
          note_1: '🔥'.repeat(4000),
          note_2: '🔥'.repeat(4000),
          note_3: '🔥'.repeat(4000),
          note_4: '🔥'.repeat(4000),
        } as unknown as TicketRecord<'incident'>['details'],
      });

      render(
        <TicketSchemaProvider schema={bigSchema}>
          <PowerSyncContext.Provider value={db}>
            <TicketDetail
              ticket={ticket}
              comments={[]}
              links={[]}
              currentUserId={operator.id}
              operators={[operator]}
              usersById={new Map([[operator.id, operator]])}
            />
          </PowerSyncContext.Provider>
        </TicketSchemaProvider>,
      );

      const note5Input = screen.getByLabelText(/note 5/i);
      fireEvent.change(note5Input, { target: { value: '🔥'.repeat(4000) } });
      fireEvent.click(screen.getByRole('button', { name: /save details/i }));

      expect((await screen.findByRole('alert')).textContent).toContain('65,536');
      expect(execute).not.toHaveBeenCalled();
    });
  });

  describe('TicketList inline cell editing validation', () => {
    it('rejects over-limit inline title and text detail edits and keeps the editor open with draft preserved', async () => {
      window.localStorage.setItem(
        'kinet.columns.ops-tickets.incident',
        JSON.stringify({ 'detail:impact': true }),
      );
      const { db, execute } = makeMockDb();
      const ticket = makeIncidentTicket();

      render(
        <TicketList
          tickets={[ticket]}
          selectedTicketId={null}
          onSelectTicket={vi.fn()}
          onOpenTicket={vi.fn()}
          filters={{ ticketType: 'incident' }}
          onFiltersChange={vi.fn()}
          operators={[operator]}
          usersById={new Map([[operator.id, operator]])}
          db={db}
        />,
      );

      // Over-limit inline title
      fireEvent.click(screen.getByRole('button', { name: 'Edit title of INC-42' }));
      const titleInput = screen.getByRole('textbox', {
        name: 'Edit title of INC-42',
      }) as HTMLInputElement;
      const longTitle = 'X'.repeat(MAX_TICKET_TITLE_CHARS + 1);
      fireEvent.change(titleInput, { target: { value: longTitle } });
      fireEvent.keyDown(titleInput, { key: 'Enter' });

      const titleAlert = await screen.findByRole('alert');
      expect(titleAlert.textContent).toContain('500');
      expect(titleInput.getAttribute('aria-invalid')).toBe('true');
      expect(titleInput.getAttribute('aria-describedby')).toBe(titleAlert.id);
      expect(titleInput.value).toBe(longTitle);
      expect(execute).not.toHaveBeenCalled();

      // Trimming title to 500 emoji chars saves cleanly
      const validEmojiTitle = '🔥'.repeat(MAX_TICKET_TITLE_CHARS);
      fireEvent.change(titleInput, { target: { value: validEmojiTitle } });
      fireEvent.keyDown(titleInput, { key: 'Enter' });
      await waitFor(() => expect(execute).toHaveBeenCalledTimes(1));

      // Over-limit inline text detail field (`impact`)
      fireEvent.click(screen.getByRole('button', { name: 'Edit Impact of INC-42' }));
      const impactInput = screen.getByRole('textbox', {
        name: 'Edit Impact of INC-42',
      }) as HTMLInputElement;
      const longImpact = 'I'.repeat(MAX_DETAIL_TEXT_CHARS + 1);
      fireEvent.change(impactInput, { target: { value: longImpact } });
      fireEvent.keyDown(impactInput, { key: 'Enter' });

      expect((await screen.findByRole('alert')).textContent).toContain('500');
      expect(impactInput.getAttribute('aria-invalid')).toBe('true');
      expect(impactInput.value).toBe(longImpact);
      expect(execute).toHaveBeenCalledTimes(1);
    });

    it('rejects inline detail edit that pushes merged details JSON over 65,536 bytes', async () => {
      window.localStorage.setItem(
        'kinet.columns.ops-tickets.incident',
        JSON.stringify({ 'detail:impact': true }),
      );
      const { db, execute } = makeMockDb();
      const bigSchema = makeMultiTextareaSchema();
      const ticket = makeIncidentTicket({
        details: {
          note_1: '🔥'.repeat(4000),
          note_2: '🔥'.repeat(4000),
          note_3: '🔥'.repeat(4000),
          note_4: '🔥'.repeat(4000),
        } as unknown as TicketRecord<'incident'>['details'],
      });

      render(
        <TicketSchemaProvider schema={bigSchema}>
          <TicketList
            tickets={[ticket]}
            selectedTicketId={null}
            onSelectTicket={vi.fn()}
            onOpenTicket={vi.fn()}
            filters={{ ticketType: 'incident' }}
            onFiltersChange={vi.fn()}
            operators={[operator]}
            usersById={new Map([[operator.id, operator]])}
            db={db}
          />
        </TicketSchemaProvider>,
      );

      fireEvent.click(screen.getByRole('button', { name: 'Edit Impact of INC-42' }));
      const impactInput = screen.getByRole('textbox', {
        name: 'Edit Impact of INC-42',
      }) as HTMLInputElement;
      fireEvent.change(impactInput, { target: { value: '🔥'.repeat(500) } });
      fireEvent.keyDown(impactInput, { key: 'Enter' });

      expect((await screen.findByRole('alert')).textContent).toContain('65,536');
      expect(impactInput.getAttribute('aria-invalid')).toBe('true');
      expect(execute).not.toHaveBeenCalled();
    });
  });
});
