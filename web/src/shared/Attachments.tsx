import { Download, FileText, Paperclip, Trash2 } from 'lucide-react';
import { type ClipboardEvent, useEffect, useRef, useState, useSyncExternalStore } from 'react';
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
import { Skeleton } from '@/components/ui/skeleton';
import { cn } from '@/lib/utils';
import { VisibilityBadge } from './DesignPrimitives';
import {
  apiFetch,
  apiFetchBlob,
  getAttachmentSettings,
  getErrorMessage,
  subscribeAuthSession,
} from './api';
import type {
  AttachmentDownloadLink,
  AttachmentSettings,
  TicketAttachmentRecord,
} from './types';

const PREVIEWABLE_IMAGE_TYPES = new Set(['image/png', 'image/jpeg', 'image/gif', 'image/webp']);

/** Maximum concurrent uploads (the API buffers each file in memory). */
const UPLOAD_CONCURRENCY = 3;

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
): Promise<TicketAttachmentRecord> {
  const form = new FormData();
  for (const [name, value] of Object.entries(fields)) {
    form.append(name, value);
  }
  form.append('file', file, file.name);
  return apiFetch<TicketAttachmentRecord>(url, { method: 'POST', body: form });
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
  anchor.download = filename;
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
      triggerDownload(imageSrc, attachment.filename);
      return;
    }
    saveAttachment(url, attachment.filename).catch((err: unknown) => {
      onError?.(
        `Unable to download ${attachment.filename}: ${getErrorMessage(err, 'download failed')}`,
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
          aria-label={`Preview ${attachment.filename}`}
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
        <span className="truncate text-sm font-medium text-foreground" title={attachment.filename}>
          {attachment.filename}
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
        aria-label={`Download ${attachment.filename}`}
        onClick={handleDownload}
      >
        <Download className="size-3.5 shrink-0" aria-hidden="true" focusable="false" />
      </Button>
      {onRemove && (
        <Button
          type="button"
          variant="ghost"
          size="compact"
          aria-label={`Remove ${attachment.filename}`}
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
        `Unable to remove ${pendingRemoval.filename}: ${getErrorMessage(err, 'removal failed')}`,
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
            onPreview={(src) => setPreview({ filename: attachment.filename, src })}
            onRemove={onRemove ? () => setPendingRemoval(attachment) : undefined}
            onError={onError}
          />
        ))}
      </ul>

      <Dialog open={preview !== null} onOpenChange={(open) => !open && setPreview(null)}>
        <DialogContent className="sm:max-w-3xl">
          <DialogTitle className="truncate pe-8">{preview?.filename}</DialogTitle>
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
              {pendingRemoval?.filename} will be permanently deleted. This is recorded in the
              ticket&apos;s audit history.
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
