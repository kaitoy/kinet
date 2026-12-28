import { Download, FileText, Paperclip, RotateCcw, Trash2, X } from 'lucide-react';
import {
  type ClipboardEvent,
  useCallback,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
  useSyncExternalStore,
} from 'react';
import {
  AlertDialog,
  AlertDialogAction,
  AlertDialogCancel,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogFooter,
  AlertDialogHeader,
  AlertDialogTitle,
} from '@/components/ui/alert-dialog';
import { Button, buttonVariants } from '@/components/ui/button';
import { Dialog, DialogContent, DialogDescription, DialogTitle } from '@/components/ui/dialog';
import { Progress } from '@/components/ui/progress';
import { Skeleton } from '@/components/ui/skeleton';
import { cn } from '@/lib/utils';
import { VisibilityBadge } from './DesignPrimitives';
import {
  ApiClientError,
  apiFetch,
  apiFetchBlob,
  ensureFreshToken,
  getAttachmentSettings,
  getErrorMessage,
  subscribeAuthSession,
} from './api';
import type {
  AttachmentDownloadLink,
  AttachmentSettings,
  TicketAttachmentRecord,
  UploadSessionResponse,
} from './types';

const PREVIEWABLE_IMAGE_TYPES = new Set(['image/png', 'image/jpeg', 'image/gif', 'image/webp']);

/**
 * Unicode bidirectional control characters (CWE-451) that can visually reorder
 * filenames to disguise a file's real extension.
 */
const BIDI_CONTROL_RE = /[\u061C\u200E\u200F\u202A-\u202E\u2066-\u2069]/g;

/**
 * Strips Unicode bidirectional control characters from an attachment filename before
 * rendering it in the UI or assigning it to a download link.
 */
export function sanitizeDisplayFilename(filename: string): string {
  return filename.replace(BIDI_CONTROL_RE, '');
}

/** Maximum concurrent uploads for the legacy batch helper (`uploadAttachments`). */
const UPLOAD_CONCURRENCY = 3;

/** Default exponential backoff delays (in ms) for transient multipart upload failures. */
const DEFAULT_RETRY_DELAYS_MS = [1000, 2000, 4000, 8000, 16000];

/** HTTP status codes treated as transient and eligible for automatic retry. */
const RETRYABLE_UPLOAD_STATUSES = new Set([408, 429, 500, 502, 503, 504]);

/** Maximum automatic session restarts allowed within a single multipart upload run. */
const MAX_SESSION_RESTARTS = 2;

let nextUploadTaskSeq = 0;

/** Lifecycle status for an individual attachment upload task in the client queue. */
export type UploadTaskStatus = 'queued' | 'uploading' | 'paused' | 'failed';

/** Public snapshot of one queued, active, paused, or failed attachment upload. */
export interface AttachmentUploadTask {
  /** Client-generated unique identifier for this upload task. */
  id: string;
  /** Original filename being uploaded. */
  filename: string;
  /** Total file size in bytes. */
  totalBytes: number;
  /** Bytes confirmed uploaded to the server so far. */
  uploadedBytes: number;
  /** Current lifecycle status of the task. */
  status: UploadTaskStatus;
  /** User-facing error message when paused or failed, or `null` otherwise. */
  error: string | null;
  /** Whether the task can be resumed from the retained `File` reference. */
  resumable: boolean;
}

/** Options for {@link useAttachmentUploadQueue}. */
export interface UseAttachmentUploadQueueOptions {
  /** Active workspace determining whether ops or portal endpoints are called. */
  workspace: 'ops' | 'portal';
  /** Target ticket UUID, or `null` when no ticket is open. */
  ticketId: string | null;
  /** Server-advertised attachment limits, or `null` when unavailable. */
  settings: AttachmentSettings | null;
  /** Called immediately when an attachment finishes uploading for the active ticket. */
  onUploaded: (record: TicketAttachmentRecord) => void;
  /** Optional override for exponential-backoff retry delays in milliseconds (primarily for tests). */
  retryDelaysMs?: number[];
}

/** Return value of {@link useAttachmentUploadQueue}. */
export interface AttachmentUploadQueueResult {
  /** Ordered list of active, queued, paused, and failed upload tasks for the current ticket. */
  tasks: AttachmentUploadTask[];
  /** `true` while any task is currently `queued` or `uploading`. */
  isUploading: boolean;
  /**
   * Validates and enqueues one or more files. Returns a combined rejection message for files
   * rejected immediately (zero-byte, oversized, or uploads disabled), or `null` otherwise.
   */
  enqueue: (files: File[], fields?: Record<string, string>) => string | null;
  /** Resumes a paused multipart upload task from the last server-confirmed part. */
  resume: (taskId: string) => void;
  /** Aborts, removes, and best-effort deletes a queued, active, paused, or failed upload task. */
  cancel: (taskId: string) => void;
}

interface InternalUploadTask {
  id: string;
  workspace: 'ops' | 'portal';
  ticketId: string;
  file: File;
  fields: Record<string, string>;
  kind: 'single' | 'multipart';
  status: UploadTaskStatus;
  uploadedBytes: number;
  error: string | null;
  resumable: boolean;
  uploadId: string | null;
  session: UploadSessionResponse | null;
  controller: AbortController | null;
  shouldSyncBeforeNextPart: boolean;
  cancelled: boolean;
}

function toPublicTask(task: InternalUploadTask): AttachmentUploadTask {
  return {
    id: task.id,
    filename: task.file.name,
    totalBytes: task.file.size,
    uploadedBytes: task.uploadedBytes,
    status: task.status,
    error: task.error,
    resumable: task.resumable,
  };
}

function singleUploadUrl(workspace: 'ops' | 'portal', ticketId: string): string {
  const encodedTicketId = encodeURIComponent(ticketId);
  return workspace === 'portal'
    ? `/api/v1/portal/tickets/${encodedTicketId}/attachments`
    : `/api/v1/tickets/${encodedTicketId}/attachments`;
}

function createUploadSessionUrl(workspace: 'ops' | 'portal', ticketId: string): string {
  const encodedTicketId = encodeURIComponent(ticketId);
  return workspace === 'portal'
    ? `/api/v1/portal/tickets/${encodedTicketId}/attachments/uploads`
    : `/api/v1/tickets/${encodedTicketId}/attachments/uploads`;
}

function uploadSessionUrl(workspace: 'ops' | 'portal', uploadId: string): string {
  const encodedUploadId = encodeURIComponent(uploadId);
  return workspace === 'portal'
    ? `/api/v1/portal/attachments/uploads/${encodedUploadId}`
    : `/api/v1/attachments/uploads/${encodedUploadId}`;
}

function createAbortError(): Error {
  if (typeof DOMException !== 'undefined') {
    return new DOMException('The operation was aborted.', 'AbortError');
  }
  const err = new Error('The operation was aborted.');
  err.name = 'AbortError';
  return err;
}

function isAbortError(err: unknown): boolean {
  return (
    (err instanceof Error || (typeof DOMException !== 'undefined' && err instanceof DOMException)) &&
    err.name === 'AbortError'
  );
}

function isCompletePhase(task: InternalUploadTask): boolean {
  return (
    task.uploadId !== null &&
    task.session !== null &&
    task.session.next_part_number > task.session.total_parts
  );
}

function isRetryableUploadError(err: unknown): boolean {
  if (isAbortError(err)) {
    return false;
  }
  if (err instanceof ApiClientError) {
    return RETRYABLE_UPLOAD_STATUSES.has(err.status);
  }
  return err instanceof TypeError;
}

function sleepWithAbort(ms: number, signal: AbortSignal): Promise<void> {
  if (signal.aborted) {
    return Promise.reject(createAbortError());
  }
  if (ms <= 0) {
    return Promise.resolve();
  }
  const delayMs = ms + Math.floor(Math.random() * ms * 0.2);
  return new Promise<void>((resolve, reject) => {
    const onAbort = () => {
      clearTimeout(timer);
      reject(createAbortError());
    };
    const timer = setTimeout(() => {
      signal.removeEventListener('abort', onAbort);
      resolve();
    }, delayMs);
    signal.addEventListener('abort', onAbort, { once: true });
  });
}

function deleteUploadSessionBestEffort(workspace: 'ops' | 'portal', uploadId: string): void {
  void apiFetch<void>(uploadSessionUrl(workspace, uploadId), { method: 'DELETE' }).catch(
    () => undefined,
  );
}

function formatCreateSessionBody(task: InternalUploadTask): string {
  const base = {
    filename: task.file.name,
    content_type: task.file.type || 'application/octet-stream',
    size_bytes: task.file.size,
  };
  if (task.workspace === 'portal') {
    return JSON.stringify(base);
  }
  const commentId = task.fields.comment_id?.trim() || null;
  return JSON.stringify({
    ...base,
    visibility: task.fields.visibility ?? 'internal',
    comment_id: commentId,
  });
}

/** Formats a byte count as a short human-readable size (for example `1.2 MB`). */
export function formatFileSize(bytes: number): string {
  if (bytes < 1024) {
    return `${bytes} B`;
  }
  const units = ['KB', 'MB', 'GB'];
  let value = bytes / 1024;
  let unit = 0;
  while (value >= 1024 && unit < units.length - 1) {
    value /= 1024;
    unit += 1;
  }
  return `${value.toFixed(value < 10 ? 1 : 0)} ${units[unit]}`;
}

/**
 * Attachment availability from the current login/refresh session (`null` when signed out),
 * re-rendering whenever the session changes. Attachment controls stay hidden unless enabled.
 */
export function useAttachmentSettings(): AttachmentSettings | null {
  return useSyncExternalStore(subscribeToSession, getAttachmentSettings);
}

function subscribeToSession(onChange: () => void): () => void {
  return subscribeAuthSession(() => onChange());
}

/** Uploads one file as `multipart/form-data` and returns the stored attachment metadata. */
export function uploadAttachment(
  url: string,
  file: File,
  fields: Record<string, string> = {},
  signal?: AbortSignal,
): Promise<TicketAttachmentRecord> {
  const form = new FormData();
  for (const [name, value] of Object.entries(fields)) {
    form.append(name, value);
  }
  form.append('file', file, file.name);
  return apiFetch<TicketAttachmentRecord>(url, { method: 'POST', body: form, signal });
}

/**
 * Uploads files (at most {@link UPLOAD_CONCURRENCY} at a time), skipping those over
 * `maxBytes`, and calls `onUploaded` per stored file. Resolves to a combined user-facing error
 * message, or `null` when every file was uploaded.
 */
export async function uploadAttachments(
  url: string,
  files: File[],
  maxBytes: number,
  fields: Record<string, string>,
  onUploaded: (record: TicketAttachmentRecord) => void,
): Promise<string | null> {
  const errors: string[] = [];
  const oversized = files.filter((file) => file.size > maxBytes);
  if (oversized.length > 0) {
    errors.push(
      `${oversized.map((file) => file.name).join(', ')} exceeds the ${formatFileSize(maxBytes)} limit.`,
    );
  }
  const queue = files.filter((file) => file.size <= maxBytes);
  const worker = async () => {
    for (let file = queue.shift(); file; file = queue.shift()) {
      try {
        onUploaded(await uploadAttachment(url, file, fields));
      } catch (err) {
        errors.push(`Unable to upload ${file.name}: ${getErrorMessage(err, 'upload failed')}.`);
      }
    }
  };
  await Promise.all(Array.from({ length: Math.min(UPLOAD_CONCURRENCY, queue.length) }, worker));
  return errors.length > 0 ? errors.join(' ') : null;
}

/**
 * Manages a sequential client-side attachment upload queue with size-based single-POST vs.
 * chunked multipart routing, per-part token refresh, automatic exponential-backoff retry with
 * server session resync, same-tab manual resume, and cancellation cleanup.
 */
export function useAttachmentUploadQueue({
  workspace,
  ticketId,
  settings,
  onUploaded,
  retryDelaysMs,
}: UseAttachmentUploadQueueOptions): AttachmentUploadQueueResult {
  const [tasks, setTasks] = useState<AttachmentUploadTask[]>([]);
  const tasksRef = useRef<InternalUploadTask[]>([]);
  const activeTaskIdRef = useRef<string | null>(null);
  const currentTicketIdRef = useRef<string | null>(ticketId);
  const currentWorkspaceRef = useRef<'ops' | 'portal'>(workspace);
  const onUploadedRef = useRef(onUploaded);
  const retryDelaysRef = useRef<number[]>(retryDelaysMs ?? DEFAULT_RETRY_DELAYS_MS);

  retryDelaysRef.current = retryDelaysMs ?? DEFAULT_RETRY_DELAYS_MS;

  const syncTasks = useCallback(() => {
    setTasks(tasksRef.current.map(toPublicTask));
  }, []);

  const removeTask = useCallback(
    (taskId: string) => {
      const next = tasksRef.current.filter((item) => item.id !== taskId);
      if (next.length !== tasksRef.current.length) {
        tasksRef.current = next;
        syncTasks();
      }
    },
    [syncTasks],
  );

  const runSingleTask = useCallback(
    async (task: InternalUploadTask) => {
      const controller = new AbortController();
      task.controller = controller;
      task.status = 'uploading';
      task.error = null;
      syncTasks();

      const isStale = () =>
        task.cancelled || controller.signal.aborted || currentTicketIdRef.current !== task.ticketId;

      try {
        const record = await uploadAttachment(
          singleUploadUrl(task.workspace, task.ticketId),
          task.file,
          task.fields,
          controller.signal,
        );
        if (isStale()) {
          return;
        }
        removeTask(task.id);
        if (record.ticket_id === currentTicketIdRef.current) {
          onUploadedRef.current(record);
        }
      } catch (err) {
        if (isStale() || isAbortError(err)) {
          return;
        }
        task.status = 'failed';
        task.resumable = false;
        task.controller = null;
        task.error = `Unable to upload ${task.file.name}: ${getErrorMessage(err, 'upload failed')}.`;
        syncTasks();
      }
    },
    [removeTask, syncTasks],
  );

  const runMultipartTask = useCallback(
    async (task: InternalUploadTask) => {
      const controller = new AbortController();
      task.controller = controller;
      task.status = 'uploading';
      task.error = null;
      syncTasks();

      const isStale = () =>
        task.cancelled || controller.signal.aborted || currentTicketIdRef.current !== task.ticketId;

      let retryIndex = 0;
      let restartCount = 0;
      let needSync = task.shouldSyncBeforeNextPart && task.uploadId !== null && !isCompletePhase(task);
      let lastFailedPartNumber: number | null = null;
      task.shouldSyncBeforeNextPart = false;

      const handleExpiredSession = (): boolean => {
        if (isStale()) {
          return false;
        }
        task.uploadId = null;
        task.session = null;
        task.uploadedBytes = 0;
        retryIndex = 0;
        lastFailedPartNumber = null;
        needSync = false;
        if (restartCount >= MAX_SESSION_RESTARTS) {
          task.status = 'paused';
          task.resumable = true;
          task.controller = null;
          task.error = `Upload paused for ${task.file.name}: upload session expired repeatedly.`;
          syncTasks();
          return false;
        }
        restartCount += 1;
        syncTasks();
        return true;
      };

      const createSession = async (): Promise<boolean> => {
        const session = await apiFetch<UploadSessionResponse>(
          createUploadSessionUrl(task.workspace, task.ticketId),
          {
            method: 'POST',
            body: formatCreateSessionBody(task),
            signal: controller.signal,
          },
        );
        if (isStale()) {
          deleteUploadSessionBestEffort(task.workspace, session.upload_id);
          return false;
        }
        task.uploadId = session.upload_id;
        task.session = session;
        task.uploadedBytes = session.uploaded_bytes;
        syncTasks();
        return true;
      };

      const syncSessionOrRestart = async (): Promise<boolean> => {
        if (!task.uploadId) {
          return createSession();
        }
        try {
          const refreshed = await apiFetch<UploadSessionResponse>(
            uploadSessionUrl(task.workspace, task.uploadId),
            {
              method: 'GET',
              signal: controller.signal,
            },
          );
          if (isStale()) {
            return false;
          }
          task.session = refreshed;
          task.uploadedBytes = refreshed.uploaded_bytes;
          if (lastFailedPartNumber !== null && refreshed.next_part_number > lastFailedPartNumber) {
            retryIndex = 0;
            lastFailedPartNumber = null;
          }
          syncTasks();
          return true;
        } catch (err) {
          if (err instanceof ApiClientError && err.status === 404) {
            return handleExpiredSession();
          }
          throw err;
        }
      };

      while (!isStale()) {
        let activePartNumber: number | null = null;
        let attemptingComplete = false;
        try {
          if (!task.session || !task.uploadId) {
            if (!(await createSession())) {
              return;
            }
            needSync = false;
          } else if (needSync) {
            if (!(await syncSessionOrRestart())) {
              return;
            }
            needSync = false;
          }

          const session = task.session;
          if (!session) {
            continue;
          }

          if (session.next_part_number <= session.total_parts) {
            const partNumber = session.next_part_number;
            activePartNumber = partNumber;
            const start = (partNumber - 1) * session.part_size_bytes;
            const end = Math.min(start + session.part_size_bytes, task.file.size);
            const chunk = task.file.slice(start, end);

            await ensureFreshToken();
            if (isStale()) {
              return;
            }

            const updated = await apiFetch<UploadSessionResponse>(
              `${uploadSessionUrl(task.workspace, session.upload_id)}/parts/${partNumber}`,
              {
                method: 'PUT',
                headers: { 'Content-Type': 'application/octet-stream' },
                body: chunk,
                signal: controller.signal,
              },
            );
            if (isStale()) {
              return;
            }
            task.session = updated;
            task.uploadedBytes = updated.uploaded_bytes;
            retryIndex = 0;
            lastFailedPartNumber = null;
            syncTasks();
            continue;
          }

          attemptingComplete = true;
          const record = await apiFetch<TicketAttachmentRecord>(
            `${uploadSessionUrl(task.workspace, session.upload_id)}/complete`,
            {
              method: 'POST',
              signal: controller.signal,
            },
          );
          if (isStale()) {
            return;
          }
          removeTask(task.id);
          if (record.ticket_id === currentTicketIdRef.current) {
            onUploadedRef.current(record);
          }
          return;
        } catch (err) {
          if (isStale() || isAbortError(err)) {
            return;
          }

          if (attemptingComplete && err instanceof ApiClientError && err.status === 404) {
            if (!handleExpiredSession()) {
              return;
            }
            continue;
          }

          if (isRetryableUploadError(err)) {
            const retryDelays = retryDelaysRef.current;
            if (retryIndex < retryDelays.length) {
              const delayMs = retryDelays[retryIndex];
              retryIndex += 1;
              if (activePartNumber !== null) {
                lastFailedPartNumber = activePartNumber;
              }
              needSync = task.uploadId !== null && !isCompletePhase(task);
              try {
                await sleepWithAbort(delayMs, controller.signal);
              } catch {
                return;
              }
              continue;
            }

            task.status = 'paused';
            task.resumable = true;
            task.controller = null;
            task.error = `Upload paused for ${task.file.name}: ${getErrorMessage(err, 'connection interrupted')}.`;
            syncTasks();
            return;
          }

          if (task.uploadId) {
            deleteUploadSessionBestEffort(task.workspace, task.uploadId);
            task.uploadId = null;
            task.session = null;
          }
          task.status = 'failed';
          task.resumable = false;
          task.controller = null;
          task.error = `Unable to upload ${task.file.name}: ${getErrorMessage(err, 'upload failed')}.`;
          syncTasks();
          return;
        }
      }
    },
    [removeTask, syncTasks],
  );

  const pumpQueue = useCallback(() => {
    if (activeTaskIdRef.current !== null) {
      return;
    }
    const next = tasksRef.current.find((item) => item.status === 'queued' && !item.cancelled);
    if (!next) {
      return;
    }
    activeTaskIdRef.current = next.id;
    const work = next.kind === 'single' ? runSingleTask(next) : runMultipartTask(next);
    void work.finally(() => {
      if (activeTaskIdRef.current === next.id) {
        activeTaskIdRef.current = null;
      }
      pumpQueue();
    });
  }, [runMultipartTask, runSingleTask]);

  // When a ticket finishes loading (null -> ticketId), sync refs synchronously on DOM commit so
  // uploads triggered as soon as the dropzone appears never see a stale null ticketId. Switching
  // between two tickets stays on passive useEffect so an in-flight upload completing during render
  // still delivers to the departing ticket's callback before cleanup runs.
  useLayoutEffect(() => {
    if (currentTicketIdRef.current === null && ticketId !== null) {
      currentTicketIdRef.current = ticketId;
      currentWorkspaceRef.current = workspace;
      onUploadedRef.current = onUploaded;
    }
  }, [ticketId, workspace, onUploaded]);

  useEffect(() => {
    currentTicketIdRef.current = ticketId;
    currentWorkspaceRef.current = workspace;
    return () => {
      if (ticketId === null) {
        return;
      }
      const departing = tasksRef.current.filter((task) => task.ticketId === ticketId);
      if (departing.length === 0) {
        return;
      }
      const remaining = tasksRef.current.filter((task) => task.ticketId !== ticketId);
      tasksRef.current = remaining;
      if (departing.some((task) => task.id === activeTaskIdRef.current)) {
        activeTaskIdRef.current = null;
      }
      for (const task of departing) {
        task.cancelled = true;
        task.controller?.abort();
        if (task.uploadId) {
          deleteUploadSessionBestEffort(task.workspace, task.uploadId);
        }
      }
      setTasks(remaining.map(toPublicTask));
    };
  }, [ticketId, workspace]);

  // Keep this effect after the [ticketId, workspace] effect so the departing ticket's tasks are
  // cancelled and currentTicketIdRef advances before onUploadedRef swaps to the next callback.
  useEffect(() => {
    onUploadedRef.current = onUploaded;
  }, [onUploaded]);

  const enqueue = useCallback(
    (files: File[], fields: Record<string, string> = {}): string | null => {
      if (files.length === 0) {
        return null;
      }
      const activeTicketId = currentTicketIdRef.current;
      if (!settings?.enabled || !activeTicketId) {
        return 'File attachments are currently unavailable.';
      }

      const errors: string[] = [];
      const empty = files.filter((file) => file.size === 0);
      if (empty.length > 0) {
        errors.push(`${empty.map((file) => file.name).join(', ')} is empty and cannot be uploaded.`);
      }
      const oversized = files.filter((file) => file.size > settings.max_bytes);
      if (oversized.length > 0) {
        errors.push(
          `${oversized.map((file) => file.name).join(', ')} exceeds the ${formatFileSize(settings.max_bytes)} limit.`,
        );
      }

      const valid = files.filter((file) => file.size > 0 && file.size <= settings.max_bytes);
      if (valid.length > 0) {
        const created: InternalUploadTask[] = valid.map((file) => {
          nextUploadTaskSeq += 1;
          return {
            id: `upload-task-${nextUploadTaskSeq}`,
            workspace: currentWorkspaceRef.current,
            ticketId: activeTicketId,
            file,
            fields: { ...fields },
            kind: file.size <= settings.single_upload_max_bytes ? 'single' : 'multipart',
            status: 'queued',
            uploadedBytes: 0,
            error: null,
            resumable: false,
            uploadId: null,
            session: null,
            controller: null,
            shouldSyncBeforeNextPart: false,
            cancelled: false,
          };
        });
        tasksRef.current = [...tasksRef.current, ...created];
        syncTasks();
        pumpQueue();
      }

      return errors.length > 0 ? errors.join(' ') : null;
    },
    [pumpQueue, settings, syncTasks],
  );

  const resume = useCallback(
    (taskId: string) => {
      const task = tasksRef.current.find((item) => item.id === taskId);
      if (!task || task.cancelled || task.status !== 'paused' || !task.resumable) {
        return;
      }
      task.status = 'queued';
      task.error = null;
      task.shouldSyncBeforeNextPart = task.uploadId !== null && !isCompletePhase(task);
      syncTasks();
      pumpQueue();
    },
    [pumpQueue, syncTasks],
  );

  const cancel = useCallback(
    (taskId: string) => {
      const task = tasksRef.current.find((item) => item.id === taskId);
      if (!task) {
        return;
      }
      task.cancelled = true;
      removeTask(taskId);
      task.controller?.abort();
      if (task.uploadId) {
        deleteUploadSessionBestEffort(task.workspace, task.uploadId);
        task.uploadId = null;
      }
      if (activeTaskIdRef.current === taskId) {
        activeTaskIdRef.current = null;
      }
      pumpQueue();
    },
    [pumpQueue, removeTask],
  );

  const isUploading = tasks.some((task) => task.status === 'queued' || task.status === 'uploading');

  return {
    tasks,
    isUploading,
    enqueue,
    resume,
    cancel,
  };
}

/** Props for {@link AttachmentUploadList}. */
export interface AttachmentUploadListProps {
  /** Active, queued, paused, and failed upload tasks to display. */
  tasks: AttachmentUploadTask[];
  /** Called when the user clicks **Resume** on a paused resumable upload. */
  onResume: (taskId: string) => void;
  /** Called when the user clicks **Cancel** on an upload task. */
  onCancel: (taskId: string) => void;
}

/**
 * Compact upload progress list rendered next to {@link AttachmentDropzone}, showing byte progress,
 * percentage, accessible progress bar, inline errors, **Resume**, and **Cancel** controls.
 */
export function AttachmentUploadList({ tasks, onResume, onCancel }: AttachmentUploadListProps) {
  if (tasks.length === 0) {
    return null;
  }

  return (
    <ul aria-label="Attachment uploads" className="flex flex-col gap-1.5">
      {tasks.map((task) => {
        const displayFilename = sanitizeDisplayFilename(task.filename);
        const percent =
          task.totalBytes > 0
            ? Math.min(100, Math.max(0, Math.round((task.uploadedBytes / task.totalBytes) * 100)))
            : 0;
        const canResume = task.status === 'paused' && task.resumable;
        const showError = task.error !== null && (task.status === 'paused' || task.status === 'failed');

        return (
          <li
            key={task.id}
            data-upload-task-id={task.id}
            data-upload-status={task.status}
            className="flex flex-col gap-1.5 rounded-[var(--radius-control)] border border-border bg-card px-2.5 py-2"
          >
            <div className="flex items-center gap-2">
              <div className="flex min-w-0 flex-1 items-baseline justify-between gap-2">
                <span className="truncate text-sm font-medium text-foreground" title={displayFilename}>
                  <bdi>{displayFilename}</bdi>
                </span>
                <div className="flex shrink-0 items-baseline gap-2">
                  <span className="font-mono text-xs text-muted-foreground tabular-nums">
                    {formatFileSize(task.uploadedBytes)} / {formatFileSize(task.totalBytes)}
                  </span>
                  <span className="font-mono text-xs text-muted-foreground tabular-nums">
                    {percent}%
                  </span>
                </div>
              </div>
              {canResume && (
                <Button
                  type="button"
                  variant="outline"
                  size="compact"
                  aria-label={`Resume ${displayFilename}`}
                  onClick={() => onResume(task.id)}
                >
                  <RotateCcw className="size-3.5 shrink-0" aria-hidden="true" focusable="false" />
                  <span>Resume</span>
                </Button>
              )}
              <Button
                type="button"
                variant="ghost"
                size="compact"
                aria-label={`Cancel ${displayFilename}`}
                onClick={() => onCancel(task.id)}
              >
                <X className="size-3.5 shrink-0" aria-hidden="true" focusable="false" />
                <span className="sr-only">Cancel</span>
              </Button>
            </div>
            <Progress value={percent} aria-label={`Upload progress for ${displayFilename}`} />
            {showError && (
              <p role="alert" className="text-xs text-destructive">
                {task.error}
              </p>
            )}
          </li>
        );
      })}
    </ul>
  );
}

/**
 * Extracts files from a paste event (for example `Ctrl+V` / `Cmd+V` screenshots), giving
 * browser-default clipboard image names a timestamped `screenshot-*` filename.
 */
export function filesFromClipboard(event: ClipboardEvent): File[] {
  const files = Array.from(event.clipboardData?.files ?? []);
  const stamp = new Date().toISOString().replace(/[:.]/g, '-');
  return files.map((file, index) => {
    if (file.name && file.name !== 'image.png') {
      return file;
    }
    const extension = file.type.split('/')[1] || 'png';
    const suffix = index > 0 ? `-${index}` : '';
    return new File([file], `screenshot-${stamp}${suffix}.${extension}`, { type: file.type });
  });
}

/**
 * Builds an `onPaste` handler that diverts pasted files (e.g. screenshots) to `onFiles`, or
 * returns `undefined` when attaching is disabled. Clipboards that also carry `text/plain`
 * (Excel ranges, Word or browser selections ship a rendered image alongside the text) paste
 * as text.
 */
export function pasteFilesHandler(
  enabled: boolean,
  onFiles: (files: File[]) => void,
): ((event: ClipboardEvent) => void) | undefined {
  if (!enabled) {
    return undefined;
  }
  return (event) => {
    if (event.clipboardData?.types?.includes('text/plain')) {
      return;
    }
    const files = filesFromClipboard(event);
    if (files.length > 0) {
      event.preventDefault();
      onFiles(files);
    }
  };
}

function triggerDownload(href: string, filename: string): void {
  const anchor = document.createElement('a');
  anchor.href = href;
  anchor.download = sanitizeDisplayFilename(filename);
  document.body.append(anchor);
  anchor.click();
  anchor.remove();
}

/**
 * Hands the download to the browser so it streams to disk instead of buffering a `Blob`.
 * Every bearer download URL `.../download` has a sibling `.../download-link` that issues a
 * short-lived URL a plain `<a href>` can open.
 */
async function saveAttachment(url: string, filename: string): Promise<void> {
  const link = await apiFetch<AttachmentDownloadLink>(`${url}-link`, { method: 'POST' });
  triggerDownload(link.url, filename);
}

interface SharedVisibilityObserver {
  ctor: typeof IntersectionObserver;
  observer: IntersectionObserver;
  callbacks: Map<Element, () => void>;
}

let sharedVisibilityObserver: SharedVisibilityObserver | null = null;

function observeThumbnailVisibility(element: Element, onVisible: () => void): () => void {
  if (typeof IntersectionObserver === 'undefined') {
    onVisible();
    return () => undefined;
  }
  if (!sharedVisibilityObserver || sharedVisibilityObserver.ctor !== IntersectionObserver) {
    sharedVisibilityObserver?.observer.disconnect();
    const callbacks = new Map<Element, () => void>();
    const observer = new IntersectionObserver((entries) => {
      for (const entry of entries) {
        if (!entry.isIntersecting) {
          continue;
        }
        const callback = callbacks.get(entry.target);
        if (callback) {
          callbacks.delete(entry.target);
          observer.unobserve(entry.target);
          callback();
        }
      }
      if (callbacks.size === 0 && sharedVisibilityObserver?.observer === observer) {
        observer.disconnect();
        sharedVisibilityObserver = null;
      }
    });
    sharedVisibilityObserver = { ctor: IntersectionObserver, observer, callbacks };
  }

  const current = sharedVisibilityObserver;
  current.callbacks.set(element, onVisible);
  current.observer.observe(element);

  return () => {
    current.callbacks.delete(element);
    current.observer.unobserve(element);
    if (current.callbacks.size === 0 && sharedVisibilityObserver === current) {
      current.observer.disconnect();
      sharedVisibilityObserver = null;
    }
  };
}

/** Fetches an authenticated image as an object URL (`<img src>` cannot send bearer tokens). */
function useAuthedObjectUrl(url: string | null): string | null {
  const [objectUrl, setObjectUrl] = useState<string | null>(null);

  useEffect(() => {
    if (!url) {
      return;
    }
    const controller = new AbortController();
    let created: string | null = null;
    apiFetchBlob(url, { signal: controller.signal }).then(
      (blob) => {
        if (controller.signal.aborted) {
          return;
        }
        created = URL.createObjectURL(blob);
        setObjectUrl(created);
      },
      () => undefined,
    );
    return () => {
      controller.abort();
      if (created) {
        URL.revokeObjectURL(created);
      }
      setObjectUrl(null);
    };
  }, [url]);

  return objectUrl;
}

interface AttachmentRowProps {
  attachment: TicketAttachmentRecord;
  url: string;
  showVisibility: boolean;
  onPreview: (src: string) => void;
  onRemove?: () => void;
  onError?: (message: string) => void;
}

/** One attachment row; visible images are fetched once and reused for the lightbox and download. */
function AttachmentRow({
  attachment,
  url,
  showVisibility,
  onPreview,
  onRemove,
  onError,
}: AttachmentRowProps) {
  const displayFilename = sanitizeDisplayFilename(attachment.filename);
  const isImage = PREVIEWABLE_IMAGE_TYPES.has(attachment.content_type);
  const rowRef = useRef<HTMLLIElement | null>(null);
  const [isVisible, setIsVisible] = useState(() => typeof IntersectionObserver === 'undefined');

  useEffect(() => {
    if (!isImage || isVisible) {
      return;
    }
    const element = rowRef.current;
    if (!element) {
      return;
    }
    return observeThumbnailVisibility(element, () => setIsVisible(true));
  }, [isImage, isVisible]);

  const imageSrc = useAuthedObjectUrl(isImage && isVisible ? url : null);

  const handleDownload = () => {
    if (imageSrc) {
      triggerDownload(imageSrc, displayFilename);
      return;
    }
    saveAttachment(url, displayFilename).catch((err: unknown) => {
      onError?.(
        `Unable to download ${displayFilename}: ${getErrorMessage(err, 'download failed')}`,
      );
    });
  };

  return (
    <li
      ref={rowRef}
      data-attachment-id={attachment.id}
      className="flex items-center gap-2.5 rounded-[var(--radius-control)] border border-border bg-card px-2 py-1.5"
    >
      {isImage ? (
        <button
          type="button"
          className="shrink-0 cursor-zoom-in rounded-[var(--radius-control)] focus-visible:outline-none focus-visible:ring-[length:var(--focus-ring-width)] focus-visible:ring-ring"
          aria-label={`Preview ${displayFilename}`}
          disabled={!imageSrc}
          onClick={() => imageSrc && onPreview(imageSrc)}
        >
          {imageSrc ? (
            <img
              src={imageSrc}
              alt=""
              width={40}
              height={40}
              loading="lazy"
              decoding="async"
              className="size-10 rounded-[var(--radius-control)] object-cover"
            />
          ) : (
            <Skeleton aria-hidden="true" className="size-10 rounded-[var(--radius-control)]" />
          )}
        </button>
      ) : (
        <FileText
          className="size-5 shrink-0 text-muted-foreground"
          aria-hidden="true"
          focusable="false"
        />
      )}
      <div className="flex min-w-0 flex-1 flex-col">
        <span className="truncate text-sm font-medium text-foreground" title={displayFilename}>
          <bdi>{displayFilename}</bdi>
        </span>
        <span className="font-mono text-xs text-muted-foreground tabular-nums">
          {formatFileSize(attachment.size_bytes)}
        </span>
      </div>
      {showVisibility && (
        <VisibilityBadge
          visibility={attachment.visibility}
          data-attachment-visibility={attachment.visibility}
        />
      )}
      <Button
        type="button"
        variant="ghost"
        size="compact"
        aria-label={`Download ${displayFilename}`}
        onClick={handleDownload}
      >
        <Download className="size-3.5 shrink-0" aria-hidden="true" focusable="false" />
      </Button>
      {onRemove && (
        <Button
          type="button"
          variant="ghost"
          size="compact"
          aria-label={`Remove ${displayFilename}`}
          onClick={onRemove}
        >
          <Trash2 className="size-3.5 shrink-0" aria-hidden="true" focusable="false" />
        </Button>
      )}
    </li>
  );
}

/** Props for {@link AttachmentList}. */
export interface AttachmentListProps {
  /** Attachments to render (nothing is rendered when empty). */
  attachments: TicketAttachmentRecord[];
  /** Builds the authenticated download URL for an attachment. */
  downloadUrl: (attachment: TicketAttachmentRecord) => string;
  /** Shows the `Public` / `Internal` visibility badge (operators only). */
  showVisibility?: boolean;
  /** Enables a confirmed Remove action when provided. */
  onRemove?: (attachment: TicketAttachmentRecord) => Promise<void>;
  /** Receives user-facing download or removal error messages. */
  onError?: (message: string) => void;
}

/**
 * Attachment list with authenticated image thumbnails, a lightbox preview, download links,
 * optional visibility badges, and an optional confirmed removal action.
 */
export function AttachmentList({
  attachments,
  downloadUrl,
  showVisibility = false,
  onRemove,
  onError,
}: AttachmentListProps) {
  const [preview, setPreview] = useState<{ filename: string; src: string } | null>(null);
  const [pendingRemoval, setPendingRemoval] = useState<TicketAttachmentRecord | null>(null);
  const [isRemoving, setIsRemoving] = useState(false);

  if (attachments.length === 0) {
    return null;
  }

  const handleConfirmRemove = async () => {
    if (!pendingRemoval || !onRemove) {
      return;
    }
    setIsRemoving(true);
    try {
      await onRemove(pendingRemoval);
    } catch (err) {
      onError?.(
        `Unable to remove ${sanitizeDisplayFilename(pendingRemoval.filename)}: ${getErrorMessage(err, 'removal failed')}`,
      );
    } finally {
      setIsRemoving(false);
      setPendingRemoval(null);
    }
  };

  return (
    <>
      <ul aria-label="Attachments" className="flex flex-col gap-1.5">
        {attachments.map((attachment) => (
          <AttachmentRow
            key={attachment.id}
            attachment={attachment}
            url={downloadUrl(attachment)}
            showVisibility={showVisibility}
            onPreview={(src) =>
              setPreview({ filename: sanitizeDisplayFilename(attachment.filename), src })
            }
            onRemove={onRemove ? () => setPendingRemoval(attachment) : undefined}
            onError={onError}
          />
        ))}
      </ul>

      <Dialog open={preview !== null} onOpenChange={(open) => !open && setPreview(null)}>
        <DialogContent className="sm:max-w-3xl">
          <DialogTitle className="truncate pe-8">
            <bdi>{preview?.filename}</bdi>
          </DialogTitle>
          <DialogDescription className="sr-only">Image attachment preview</DialogDescription>
          {preview && (
            <img
              src={preview.src}
              alt={preview.filename}
              className="max-h-[70vh] w-full rounded-[var(--radius-control)] object-contain"
            />
          )}
        </DialogContent>
      </Dialog>

      <AlertDialog
        open={pendingRemoval !== null}
        onOpenChange={(open) => !open && !isRemoving && setPendingRemoval(null)}
      >
        <AlertDialogContent>
          <AlertDialogHeader>
            <AlertDialogTitle>Remove attachment?</AlertDialogTitle>
            <AlertDialogDescription>
              <bdi>{pendingRemoval ? sanitizeDisplayFilename(pendingRemoval.filename) : ''}</bdi>{' '}
              will be permanently deleted. This is recorded in the ticket&apos;s audit history.
            </AlertDialogDescription>
          </AlertDialogHeader>
          <AlertDialogFooter>
            <AlertDialogCancel type="button" disabled={isRemoving}>
              Cancel
            </AlertDialogCancel>
            <AlertDialogAction
              type="button"
              disabled={isRemoving}
              className={buttonVariants({ variant: 'destructive' })}
              onClick={(event) => {
                event.preventDefault();
                void handleConfirmRemove();
              }}
            >
              {isRemoving ? 'Removing...' : 'Remove'}
            </AlertDialogAction>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>
    </>
  );
}

/** Props for {@link AttachmentDropzone}. */
export interface AttachmentDropzoneProps {
  /** Receives files chosen via drag-and-drop or the file picker. */
  onFiles: (files: File[]) => void;
  /** Shows an uploading state and disables the picker. */
  busy?: boolean;
  /** Disables dropping and picking files. */
  disabled?: boolean;
  /** Helper text shown next to the picker. */
  hint?: string;
}

/** Drag-and-drop target with an **Attach files** picker button. */
export function AttachmentDropzone({
  onFiles,
  busy = false,
  disabled = false,
  hint = 'Drop files here, or paste a screenshot into the text box.',
}: AttachmentDropzoneProps) {
  const inputRef = useRef<HTMLInputElement | null>(null);
  const [dragging, setDragging] = useState(false);

  return (
    <div
      data-dragging={dragging || undefined}
      onDragOver={(event) => {
        if (disabled) {
          return;
        }
        event.preventDefault();
        setDragging(true);
      }}
      onDragLeave={() => setDragging(false)}
      onDrop={(event) => {
        event.preventDefault();
        setDragging(false);
        const files = Array.from(event.dataTransfer?.files ?? []);
        if (!disabled && files.length > 0) {
          onFiles(files);
        }
      }}
      className={cn(
        'flex flex-wrap items-center gap-2 rounded-[var(--radius-control)] border border-dashed border-border px-3 py-2 text-xs text-muted-foreground transition-colors duration-[var(--motion-duration-fast)]',
        dragging && 'border-primary bg-muted',
      )}
    >
      <input
        ref={inputRef}
        type="file"
        multiple
        hidden
        aria-label="Attach files"
        onChange={(event) => {
          const files = Array.from(event.target.files ?? []);
          event.target.value = '';
          if (files.length > 0) {
            onFiles(files);
          }
        }}
      />
      <Button
        type="button"
        variant="outline"
        size="compact"
        disabled={disabled || busy}
        onClick={() => inputRef.current?.click()}
      >
        <Paperclip className="size-3.5 shrink-0" aria-hidden="true" focusable="false" />
        <span>{busy ? 'Uploading...' : 'Attach files'}</span>
      </Button>
      <span>{hint}</span>
    </div>
  );
}
