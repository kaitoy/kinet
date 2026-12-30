import { X } from 'lucide-react';
import { useId } from 'react';
import { Badge } from '@/components/ui/badge';
import { Checkbox } from '@/components/ui/checkbox';
import { Input } from '@/components/ui/input';
import { Label } from '@/components/ui/label';
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@/components/ui/select';
import type { ApprovalQuorumMode, TicketFieldOption, UserGroupRecord, UserRecord } from '@/shared/types';

/** Human-readable labels of the quorum rules. */
export const QUORUM_LABELS: Record<ApprovalQuorumMode, string> = {
  any: 'Any approver',
  all: 'All approvers',
  min_count: 'Minimum number',
};

/** Approvers chosen in a form: individual users and whole groups. */
export interface ApproverSelection {
  approver_user_ids: string[];
  approver_group_ids: string[];
}

/** Props for {@link ApproverPicker}. */
export interface ApproverPickerProps {
  value: ApproverSelection;
  /** All users, including requesters, who approve in the portal. */
  users: readonly UserRecord[];
  groups: readonly UserGroupRecord[];
  onChange: (next: ApproverSelection) => void;
}

/** Chooses users and user groups as approvers. */
export function ApproverPicker({ value, users, groups, onChange }: ApproverPickerProps) {
  const id = useId();
  const { approver_user_ids: userIds, approver_group_ids: groupIds } = value;
  const chosen = [
    ...groupIds.map((groupId) => ({
      key: groupId,
      name: `${groups.find((g) => g.id === groupId)?.name ?? groupId} (group)`,
      remove: () => onChange({ ...value, approver_group_ids: groupIds.filter((g) => g !== groupId) }),
    })),
    ...userIds.map((userId) => ({
      key: userId,
      name: users.find((u) => u.id === userId)?.display_name ?? userId,
      remove: () => onChange({ ...value, approver_user_ids: userIds.filter((u) => u !== userId) }),
    })),
  ];
  return (
    <div className="flex flex-col gap-1">
      <Label htmlFor={id}>Approvers</Label>
      <div className="flex flex-wrap items-center gap-1.5">
        {chosen.map(({ key, name, remove }) => (
          <Badge key={key} variant="outline" className="gap-1 pe-0.5">
            <span>{name}</span>
            <button
              type="button"
              aria-label={`Remove approver ${name}`}
              className="cursor-pointer rounded-sm p-0.5 hover:bg-muted"
              onClick={remove}
            >
              <X className="size-3" aria-hidden="true" focusable="false" />
            </button>
          </Badge>
        ))}
        <Select
          value=""
          onValueChange={(picked) => {
            const [kind, pickedId] = picked.split(':');
            onChange(
              kind === 'group'
                ? { ...value, approver_group_ids: [...groupIds, pickedId] }
                : { ...value, approver_user_ids: [...userIds, pickedId] },
            );
          }}
        >
          <SelectTrigger id={id} className="h-7 w-auto text-xs">
            <SelectValue placeholder="Add approver" />
          </SelectTrigger>
          <SelectContent>
            {groups
              .filter((g) => g.is_active && !groupIds.includes(g.id))
              .map((g) => (
                <SelectItem key={g.id} value={`group:${g.id}`}>
                  {`${g.name} (group)`}
                </SelectItem>
              ))}
            {users
              .filter((u) => u.is_active && !userIds.includes(u.id))
              .map((u) => (
                <SelectItem key={u.id} value={`user:${u.id}`}>
                  {`${u.display_name} (${u.email})`}
                </SelectItem>
              ))}
          </SelectContent>
        </Select>
      </div>
    </div>
  );
}

/** Quorum chosen in a form; `required_count` is the text of a number input. */
export interface QuorumSelection {
  quorum_mode: ApprovalQuorumMode;
  required_count: string;
}

/** Props for {@link QuorumFields}. */
export interface QuorumFieldsProps {
  value: QuorumSelection;
  onChange: (next: QuorumSelection) => void;
}

/** Chooses how many approvers must approve. */
export function QuorumFields({ value, onChange }: QuorumFieldsProps) {
  const id = useId();
  return (
    <>
      <div className="flex flex-col gap-1">
        <Label htmlFor={`${id}-mode`}>Required approvals</Label>
        <Select
          value={value.quorum_mode}
          onValueChange={(mode) => onChange({ ...value, quorum_mode: mode as ApprovalQuorumMode })}
        >
          <SelectTrigger id={`${id}-mode`} className="w-full">
            <SelectValue />
          </SelectTrigger>
          <SelectContent>
            {Object.entries(QUORUM_LABELS).map(([mode, label]) => (
              <SelectItem key={mode} value={mode}>
                {label}
              </SelectItem>
            ))}
          </SelectContent>
        </Select>
      </div>
      {value.quorum_mode === 'min_count' && (
        <div className="flex flex-col gap-1">
          <Label htmlFor={`${id}-count`}>Number of approvals</Label>
          <Input
            id={`${id}-count`}
            type="number"
            required
            min={1}
            max={100}
            step={1}
            value={value.required_count}
            onChange={(event) => onChange({ ...value, required_count: event.target.value })}
          />
        </div>
      )}
    </>
  );
}

/** Props for {@link GatedStatusesField}. */
export interface GatedStatusesFieldProps {
  options: readonly TicketFieldOption[];
  value: readonly string[];
  onChange: (next: string[]) => void;
}

/** Chooses the statuses a ticket cannot enter before approval. */
export function GatedStatusesField({ options, value, onChange }: GatedStatusesFieldProps) {
  const id = useId();
  return (
    <fieldset className="m-0 flex min-w-0 flex-col gap-1.5 border-0 p-0">
      <legend className="mb-1 p-0 text-sm font-medium text-foreground">
        Blocked until approved
      </legend>
      <div className="flex flex-wrap gap-x-4 gap-y-1.5">
        {options.map((option) => (
          <span key={option.option_key} className="inline-flex items-center gap-1.5">
            <Checkbox
              id={`${id}-${option.option_key}`}
              checked={value.includes(option.option_key)}
              onCheckedChange={(checked) =>
                onChange(
                  checked === true
                    ? [...value, option.option_key]
                    : value.filter((status) => status !== option.option_key),
                )
              }
            />
            <Label htmlFor={`${id}-${option.option_key}`} className="font-normal">
              {option.label}
            </Label>
          </span>
        ))}
      </div>
    </fieldset>
  );
}
