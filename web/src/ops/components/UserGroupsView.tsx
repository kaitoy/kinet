import { AlertCircle, Pencil, Plus, Power, X } from 'lucide-react';
import { type ChangeEvent, type FormEvent, useId, useState } from 'react';
import { Alert, AlertDescription } from '@/components/ui/alert';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Card } from '@/components/ui/card';
import { Input } from '@/components/ui/input';
import { Label } from '@/components/ui/label';
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@/components/ui/select';
import { Textarea } from '@/components/ui/textarea';
import { cn } from '@/lib/utils';
import { apiFetch, getErrorMessage } from '@/shared/api';
import { UserStatusBadge, WorkspaceViewHeader } from '@/shared/DesignPrimitives';
import type { UserGroupRecord, UserRecord } from '@/shared/types';

/** Props for {@link UserGroupsView}. */
export interface UserGroupsViewProps {
  /** User groups from local synced SQLite. */
  groups: readonly UserGroupRecord[];
  /** Active operator and admin users that can be added as members. */
  operators: readonly UserRecord[];
  /** Lookup of all known users for labeling existing members. */
  usersById: Map<string, UserRecord>;
  /** Returns to the ticket list. */
  onBackToActive?: () => void;
}

interface GroupDraft {
  name: string;
  slug: string;
  description: string;
}

const EMPTY_DRAFT: GroupDraft = { name: '', slug: '', description: '' };

/**
 * Admin screen for creating user groups, editing them, toggling their active state, and managing
 * their operator/admin members. Reads groups from local SQLite and writes through the admin REST
 * API; changes appear once PowerSync replicates them back.
 */
export function UserGroupsView({ groups, operators, usersById, onBackToActive }: UserGroupsViewProps) {
  const idPrefix = useId();
  const [createDraft, setCreateDraft] = useState<GroupDraft>(EMPTY_DRAFT);
  const [editingId, setEditingId] = useState<string | null>(null);
  const [editDraft, setEditDraft] = useState<GroupDraft>(EMPTY_DRAFT);
  const [pending, setPending] = useState(false);
  const [error, setError] = useState<string | null>(null);

  async function run(path: string, method: string, body?: unknown): Promise<boolean> {
    setPending(true);
    setError(null);
    try {
      await apiFetch(path, {
        method,
        body: body === undefined ? undefined : JSON.stringify(body),
      });
      return true;
    } catch (err) {
      setError(getErrorMessage(err, 'The change could not be saved.'));
      return false;
    } finally {
      setPending(false);
    }
  }

  async function handleCreate(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    if (await run('/api/v1/user-groups', 'POST', createDraft)) {
      setCreateDraft(EMPTY_DRAFT);
    }
  }

  async function handleSaveEdit(event: FormEvent<HTMLFormElement>, groupId: string) {
    event.preventDefault();
    if (await run(`/api/v1/user-groups/${groupId}`, 'PATCH', editDraft)) {
      setEditingId(null);
    }
  }

  return (
    <section className="flex min-w-0 flex-col gap-3.5" aria-label="User Groups">
      <Card className="gap-3 p-4">
        <WorkspaceViewHeader
          title="User Groups"
          count={`${groups.length} ${groups.length === 1 ? 'group' : 'groups'}`}
          onBack={onBackToActive}
        />

        <form
          aria-label="New user group"
          className="grid grid-cols-1 items-end gap-2 sm:grid-cols-[1fr_1fr_2fr_auto]"
          onSubmit={(event) => void handleCreate(event)}
        >
          <GroupFields
            idPrefix={`${idPrefix}-new`}
            draft={createDraft}
            onChange={setCreateDraft}
            multilineDescription={false}
          />
          <Button type="submit" size="compact" disabled={pending}>
            <Plus className="size-3.5 shrink-0" aria-hidden="true" focusable="false" />
            <span>New Group</span>
          </Button>
        </form>
      </Card>

      {error && (
        <Alert variant="destructive" className="items-center">
          <AlertCircle aria-hidden="true" focusable="false" />
          <AlertDescription>{error}</AlertDescription>
        </Alert>
      )}

      {groups.length === 0 && (
        <p className="px-1 text-sm text-muted-foreground">
          No user groups yet. Create one to assign tickets to a group.
        </p>
      )}

      <ul className="flex flex-col gap-3">
        {groups.map((group) => {
          const memberSet = new Set(group.member_ids);
          const candidates = operators.filter((op) => !memberSet.has(op.id));
          return (
            <li key={group.id}>
              <Card className="gap-3 p-4" aria-label={`Group ${group.name}`}>
                {editingId === group.id ? (
                  <form
                    aria-label={`Edit ${group.name}`}
                    className="grid grid-cols-1 gap-2 sm:grid-cols-2"
                    onSubmit={(event) => void handleSaveEdit(event, group.id)}
                  >
                    <GroupFields
                      idPrefix={`${idPrefix}-${group.id}`}
                      draft={editDraft}
                      onChange={setEditDraft}
                      multilineDescription
                    />
                    <div className="flex gap-2 sm:col-span-2">
                      <Button type="submit" size="compact" disabled={pending}>
                        Save
                      </Button>
                      <Button
                        type="button"
                        variant="outline"
                        size="compact"
                        onClick={() => setEditingId(null)}
                      >
                        Cancel
                      </Button>
                    </div>
                  </form>
                ) : (
                  <div className="flex flex-wrap items-start justify-between gap-2">
                    <div className="flex min-w-0 flex-col gap-0.5">
                      <div className="inline-flex flex-wrap items-center gap-2">
                        <h3 className="text-base font-semibold text-foreground">{group.name}</h3>
                        <span className="font-mono text-xs text-muted-foreground">{group.slug}</span>
                        {!group.is_active && <UserStatusBadge isActive={false} />}
                      </div>
                      {group.description && (
                        <p className="text-[0.8125rem] text-muted-foreground">{group.description}</p>
                      )}
                    </div>
                    <div className="inline-flex gap-2">
                      <Button
                        type="button"
                        variant="outline"
                        size="compact"
                        onClick={() => {
                          setEditingId(group.id);
                          setEditDraft({
                            name: group.name,
                            slug: group.slug,
                            description: group.description,
                          });
                        }}
                      >
                        <Pencil className="size-3.5 shrink-0" aria-hidden="true" focusable="false" />
                        <span>Edit</span>
                      </Button>
                      <Button
                        type="button"
                        variant="outline"
                        size="compact"
                        disabled={pending}
                        onClick={() =>
                          void run(`/api/v1/user-groups/${group.id}`, 'PATCH', {
                            is_active: !group.is_active,
                          })
                        }
                      >
                        <Power className="size-3.5 shrink-0" aria-hidden="true" focusable="false" />
                        <span>{group.is_active ? 'Deactivate' : 'Activate'}</span>
                      </Button>
                    </div>
                  </div>
                )}

                <div className="flex flex-wrap items-center gap-1.5">
                  {group.member_ids.length === 0 && (
                    <span className="text-[0.8125rem] text-muted-foreground">No members</span>
                  )}
                  {group.member_ids.map((memberId) => {
                    const name = usersById.get(memberId)?.display_name ?? memberId;
                    return (
                      <Badge key={memberId} variant="outline" className="gap-1 pe-0.5">
                        <span>{name}</span>
                        <button
                          type="button"
                          aria-label={`Remove ${name} from ${group.name}`}
                          disabled={pending}
                          className="cursor-pointer rounded-sm p-0.5 hover:bg-muted"
                          onClick={() =>
                            void run(`/api/v1/user-groups/${group.id}/members/${memberId}`, 'DELETE')
                          }
                        >
                          <X className="size-3" aria-hidden="true" focusable="false" />
                        </button>
                      </Badge>
                    );
                  })}
                  {candidates.length > 0 && (
                    <Select
                      value=""
                      disabled={pending}
                      onValueChange={(userId) =>
                        void run(`/api/v1/user-groups/${group.id}/members/${userId}`, 'PUT')
                      }
                    >
                      <SelectTrigger
                        aria-label={`Add member to ${group.name}`}
                        className="h-7 w-auto text-xs"
                      >
                        <SelectValue placeholder="Add member" />
                      </SelectTrigger>
                      <SelectContent>
                        {candidates.map((op) => (
                          <SelectItem key={op.id} value={op.id}>
                            {op.display_name}
                          </SelectItem>
                        ))}
                      </SelectContent>
                    </Select>
                  )}
                </div>
              </Card>
            </li>
          );
        })}
      </ul>
    </section>
  );
}

interface GroupFieldsProps {
  idPrefix: string;
  draft: GroupDraft;
  onChange: (next: GroupDraft) => void;
  multilineDescription: boolean;
}

function GroupFields({ idPrefix, draft, onChange, multilineDescription }: GroupFieldsProps) {
  const descriptionProps = {
    id: `${idPrefix}-description`,
    maxLength: 2000,
    value: draft.description,
    onChange: (event: ChangeEvent<HTMLInputElement | HTMLTextAreaElement>) =>
      onChange({ ...draft, description: event.target.value }),
  };
  return (
    <>
      <div className="flex flex-col gap-1">
        <Label htmlFor={`${idPrefix}-name`}>Name</Label>
        <Input
          id={`${idPrefix}-name`}
          required
          maxLength={200}
          value={draft.name}
          onChange={(event) => onChange({ ...draft, name: event.target.value })}
        />
      </div>
      <div className="flex flex-col gap-1">
        <Label htmlFor={`${idPrefix}-slug`}>Slug</Label>
        <Input
          id={`${idPrefix}-slug`}
          required
          maxLength={64}
          pattern="[a-z0-9]+(-[a-z0-9]+)*"
          title="Lowercase letters, digits, and single hyphens"
          spellCheck={false}
          autoCapitalize="none"
          value={draft.slug}
          onChange={(event) => onChange({ ...draft, slug: event.target.value })}
        />
      </div>
      <div className={cn('flex flex-col gap-1', multilineDescription && 'sm:col-span-2')}>
        <Label htmlFor={descriptionProps.id}>Description</Label>
        {multilineDescription ? <Textarea {...descriptionProps} /> : <Input {...descriptionProps} />}
      </div>
    </>
  );
}
