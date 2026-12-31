import {
  AlertCircle,
  CheckCircle2,
  ImagePlus,
  MailWarning,
  Send,
  Trash2,
  Upload,
} from 'lucide-react';
import { type ChangeEvent, useEffect, useId, useRef, useState } from 'react';
import { useAuth } from '@/auth/AuthContext';
import { Alert, AlertDescription, AlertTitle } from '@/components/ui/alert';
import { Button } from '@/components/ui/button';
import {
  Card,
  CardContent,
  CardDescription,
  CardHeader,
  CardTitle,
} from '@/components/ui/card';
import { Separator } from '@/components/ui/separator';
import { cn } from '@/lib/utils';
import {
  EmailVerificationBadge,
  RoleBadge,
  UserStatusBadge,
  WorkspaceViewHeader,
} from './DesignPrimitives';
import { ChangePasswordCard } from './ChangePasswordCard';
import { ConnectedAppsCard } from './ConnectedAppsCard';
import { TwoFactorCard } from './TwoFactorCard';
import { UserAvatar } from './UserAvatar';
import {
  ApiClientError,
  getErrorMessage,
  getSessionEpoch,
  resendVerificationEmail,
  updateCurrentUser,
} from './api';
import { normalizeAvatarStyle } from './avatarGenerator';
import { NotificationPreferencesCard } from './notifications/NotificationPreferencesCard';
import {
  AVATAR_STYLES,
  AVATAR_STYLE_LABELS,
  USER_ROLE_LABELS,
  type AvatarStyle,
} from './types';

/** Maximum accepted custom avatar upload size in bytes (2 MiB). */
export const MAX_AVATAR_UPLOAD_BYTES = 2 * 1024 * 1024;

const ALLOWED_AVATAR_MIME_TYPES = new Set([
  'image/png',
  'image/jpeg',
  'image/webp',
  'image/gif',
]);

const AVATAR_STYLE_DESCRIPTIONS: Record<AvatarStyle, string> = {
  emblem: 'Geometric chevron-and-node crest.',
  critter: 'Bilateral 9×9 pixel creature.',
};

function formatFileSize(bytes: number): string {
  if (bytes >= 1024 * 1024) {
    return `${(bytes / (1024 * 1024)).toFixed(1)} MiB`;
  }
  if (bytes >= 1024) {
    return `${Math.max(1, Math.round(bytes / 1024))} KiB`;
  }
  return `${bytes} B`;
}

/** Props for {@link ProfileView}. */
export interface ProfileViewProps {
  /** Active workspace (`'ops'` or `'portal'`) controlling layout width and context. */
  workspaceKey: 'ops' | 'portal';
  /** Label for the back navigation button. */
  backLabel: string;
  /** Callback invoked to return to the workspace's primary ticket view. */
  onBack: () => void;
}

/**
 * Signed-in user profile view shared by the Operator Workbench and Requester Portal.
 * Displays read-only account attributes (including email verification state and a
 * resend action for unverified tenant accounts) and lets the user upload or remove a
 * custom avatar image, choose their generated fallback avatar style (`Kinet Emblem` or
 * `Kinetic Critter`), change their password via {@link ChangePasswordCard}, manage
 * two-factor authentication via {@link TwoFactorCard}, disconnect AI apps via
 * {@link ConnectedAppsCard}, and manage email notification preferences via the embedded
 * {@link NotificationPreferencesCard}.
 * Zero PowerSync/WASM imports.
 */
export function ProfileView({ workspaceKey, backLabel, onBack }: ProfileViewProps) {
  const { user, impersonatedBy, refreshProfile, updateAvatarStyle, uploadAvatar, deleteAvatar } =
    useAuth();
  const fileInputRef = useRef<HTMLInputElement | null>(null);
  const uploadHintId = useId();
  const styleHeadingId = useId();
  const verificationHeadingId = useId();

  const [selectedFile, setSelectedFile] = useState<File | null>(null);
  const [previewUrl, setPreviewUrl] = useState<string | null>(null);
  const [uploading, setUploading] = useState(false);
  const [removing, setRemoving] = useState(false);
  const [savingStyle, setSavingStyle] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [statusMessage, setStatusMessage] = useState<string | null>(null);
  const [resendingVerification, setResendingVerification] = useState(false);
  const [verificationError, setVerificationError] = useState<string | null>(null);
  const [verificationStatus, setVerificationStatus] = useState<string | null>(null);

  const userId = user?.id ?? null;
  const userEmail = user?.email ?? null;
  const userRole = user?.role ?? null;
  const emailVerified = user?.email_verified;

  useEffect(() => {
    const previousTitle = document.title;
    document.title = 'Profile | kinet';
    return () => {
      document.title = previousTitle;
    };
  }, []);

  useEffect(() => {
    if (!userId || typeof refreshProfile !== 'function') {
      return;
    }
    void refreshProfile().catch(() => undefined);
  }, [userId, refreshProfile]);

  useEffect(() => {
    setVerificationError(null);
    setVerificationStatus(null);
  }, [userId, userEmail]);

  useEffect(() => {
    if (!userId || userRole === 'super_admin' || emailVerified !== false) {
      return;
    }
    function handleVisibilityChange() {
      if (document.visibilityState === 'visible' && typeof refreshProfile === 'function') {
        void refreshProfile().catch(() => undefined);
      }
    }
    document.addEventListener('visibilitychange', handleVisibilityChange);
    return () => {
      document.removeEventListener('visibilitychange', handleVisibilityChange);
    };
  }, [userId, userRole, emailVerified, refreshProfile]);

  useEffect(() => {
    if (!previewUrl) {
      return;
    }
    return () => {
      if (typeof URL !== 'undefined' && typeof URL.revokeObjectURL === 'function') {
        URL.revokeObjectURL(previewUrl);
      }
    };
  }, [previewUrl]);

  if (!user) {
    return null;
  }

  const currentStyle = normalizeAvatarStyle(user.avatar_style);
  const hasCustomImage = Boolean(user.avatar_updated_at);
  const busy = uploading || removing || savingStyle;
  const showEmailVerification = user.role !== 'super_admin';
  const isEmailUnverified = showEmailVerification && user.email_verified === false;

  async function handleResendVerification() {
    if (!user || resendingVerification || !isEmailUnverified) {
      return;
    }
    const epoch = getSessionEpoch();
    const targetEmail = user.email;
    setResendingVerification(true);
    setVerificationError(null);
    setVerificationStatus(null);
    try {
      await resendVerificationEmail();
      if (epoch !== getSessionEpoch()) {
        return;
      }
      setVerificationStatus(
        `Verification email sent to ${targetEmail}. Open the link within 24 hours to verify your address.`,
      );
    } catch (err) {
      if (epoch !== getSessionEpoch()) {
        return;
      }
      if (err instanceof ApiClientError && err.status === 409) {
        try {
          const refreshed =
            typeof refreshProfile === 'function' ? await refreshProfile() : null;
          if (epoch !== getSessionEpoch()) {
            return;
          }
          if (!refreshed?.email_verified) {
            updateCurrentUser({ email_verified: true }, epoch);
          }
        } catch {
          updateCurrentUser({ email_verified: true }, epoch);
        }
        if (epoch === getSessionEpoch()) {
          setVerificationStatus('Your email address is already verified.');
        }
        return;
      }
      setVerificationError(getErrorMessage(err, 'Unable to send verification email.'));
    } finally {
      if (epoch === getSessionEpoch()) {
        setResendingVerification(false);
      }
    }
  }

  function clearSelectedFile() {
    setSelectedFile(null);
    setPreviewUrl(null);
    if (fileInputRef.current) {
      fileInputRef.current.value = '';
    }
  }

  function handleFileSelect(event: ChangeEvent<HTMLInputElement>) {
    const file = event.target.files?.[0] ?? null;
    setError(null);
    setStatusMessage(null);

    if (!file) {
      clearSelectedFile();
      return;
    }

    if (file.size === 0) {
      clearSelectedFile();
      setError('Selected image file is empty.');
      return;
    }

    if (file.size > MAX_AVATAR_UPLOAD_BYTES) {
      clearSelectedFile();
      setError('Image exceeds the 2 MiB size limit.');
      return;
    }

    const mime = file.type.trim().toLowerCase();
    if (mime && !ALLOWED_AVATAR_MIME_TYPES.has(mime)) {
      clearSelectedFile();
      setError('Unsupported image format. Choose a PNG, JPEG, WebP, or GIF file.');
      return;
    }

    setSelectedFile(file);
    if (typeof URL !== 'undefined' && typeof URL.createObjectURL === 'function') {
      setPreviewUrl(URL.createObjectURL(file));
    } else {
      setPreviewUrl(null);
    }
  }

  async function handleUpload() {
    if (!selectedFile || busy) {
      return;
    }
    setUploading(true);
    setError(null);
    setStatusMessage(null);
    try {
      await uploadAvatar(selectedFile);
      clearSelectedFile();
      setStatusMessage('Profile image updated.');
    } catch (err) {
      setError(getErrorMessage(err, 'Unable to upload avatar image.'));
    } finally {
      setUploading(false);
    }
  }

  async function handleRemoveImage() {
    if (!hasCustomImage || busy) {
      return;
    }
    setRemoving(true);
    setError(null);
    setStatusMessage(null);
    try {
      await deleteAvatar();
      clearSelectedFile();
      setStatusMessage('Custom image removed. Showing generated avatar.');
    } catch (err) {
      setError(getErrorMessage(err, 'Unable to remove avatar image.'));
    } finally {
      setRemoving(false);
    }
  }

  async function handleSelectStyle(nextStyle: AvatarStyle) {
    if (savingStyle || nextStyle === currentStyle) {
      return;
    }
    setSavingStyle(true);
    setError(null);
    setStatusMessage(null);
    try {
      await updateAvatarStyle(nextStyle);
      setStatusMessage(`Generated avatar style updated to ${AVATAR_STYLE_LABELS[nextStyle]}.`);
    } catch (err) {
      setError(getErrorMessage(err, 'Unable to update avatar style.'));
    } finally {
      setSavingStyle(false);
    }
  }

  return (
    <section
      aria-labelledby="profile-view-heading"
      data-profile-workspace={workspaceKey}
      className={cn(
        'flex flex-col gap-4',
        workspaceKey === 'ops' ? 'mx-auto w-full max-w-3xl pb-6' : 'w-full',
      )}
    >
      <WorkspaceViewHeader
        title={<span id="profile-view-heading">Profile</span>}
        backLabel={backLabel}
        onBack={onBack}
      />

      <Card className="gap-4 py-5">
        <CardHeader className="flex flex-row flex-wrap items-center gap-4 px-5 py-0">
          <UserAvatar
            seed={user.id}
            userId={user.id}
            variant={currentStyle}
            avatarUpdatedAt={user.avatar_updated_at}
            previewUrl={previewUrl}
            shape="circle"
            size={72}
            className="size-[72px]"
          />
          <div className="flex min-w-0 flex-1 flex-col gap-1">
            <CardTitle className="truncate text-lg font-bold text-foreground">
              {user.display_name}
            </CardTitle>
            <CardDescription className="truncate font-mono text-xs text-muted-foreground">
              {user.email}
            </CardDescription>
            <div className="mt-1 flex flex-wrap items-center gap-2">
              <RoleBadge role={user.role} />
              {user.is_active !== undefined && <UserStatusBadge isActive={user.is_active} />}
            </div>
          </div>
        </CardHeader>

        <Separator />

        <CardContent className="flex flex-col gap-4 px-5 py-0">
          <dl className="grid grid-cols-1 gap-4 text-sm sm:grid-cols-2">
            <div>
              <dt className="text-xs font-semibold text-muted-foreground">Display Name</dt>
              <dd className="mt-0.5 text-foreground">{user.display_name}</dd>
            </div>
            <div>
              <dt className="text-xs font-semibold text-muted-foreground">Email</dt>
              <dd className="mt-0.5 flex flex-wrap items-center gap-2 break-all font-mono text-xs text-foreground">
                <span>{user.email}</span>
                {showEmailVerification && user.email_verified !== undefined && (
                  <EmailVerificationBadge verified={user.email_verified} />
                )}
              </dd>
            </div>
            <div>
              <dt className="text-xs font-semibold text-muted-foreground">Role</dt>
              <dd className="mt-0.5 text-foreground">{USER_ROLE_LABELS[user.role]}</dd>
            </div>
            {user.is_active !== undefined && (
              <div>
                <dt className="text-xs font-semibold text-muted-foreground">Account Status</dt>
                <dd className="mt-0.5 text-foreground">{user.is_active ? 'Active' : 'Inactive'}</dd>
              </div>
            )}
          </dl>

          {isEmailUnverified && (
            <Alert
              role="region"
              aria-labelledby={verificationHeadingId}
              className="border-[var(--color-waiting-border)] bg-[var(--color-waiting-bg)] text-[var(--color-waiting-fg)] [&>svg]:text-[var(--color-waiting-fg)] *:data-[slot=alert-description]:text-[var(--color-waiting-fg)]"
            >
              <MailWarning aria-hidden="true" focusable="false" />
              <AlertTitle id={verificationHeadingId}>Email address not verified</AlertTitle>
              <AlertDescription className="w-full gap-3">
                <p>
                  Notification emails are paused until you verify your email address. In-app
                  notifications continue as usual.
                </p>
                <div className="flex flex-wrap items-center gap-2">
                  <Button
                    type="button"
                    variant="outline"
                    size="sm"
                    disabled={resendingVerification}
                    onClick={() => void handleResendVerification()}
                    className="min-w-48 bg-card text-foreground"
                  >
                    <Send className="size-3.5 shrink-0" aria-hidden="true" focusable="false" />
                    <span>
                      {resendingVerification ? 'Sending...' : 'Resend verification email'}
                    </span>
                  </Button>
                </div>
              </AlertDescription>
            </Alert>
          )}

          {verificationError && (
            <Alert variant="destructive">
              <AlertCircle aria-hidden="true" focusable="false" />
              <AlertDescription>{verificationError}</AlertDescription>
            </Alert>
          )}

          {verificationStatus && !verificationError && (
            <div
              role="status"
              className="flex items-center gap-2 rounded-[var(--radius-control)] border border-[var(--color-resolved-border)] bg-[var(--color-resolved-bg)] px-3 py-2 text-sm text-[var(--color-resolved-fg)]"
            >
              <CheckCircle2 className="size-4 shrink-0" aria-hidden="true" focusable="false" />
              <span>{verificationStatus}</span>
            </div>
          )}
        </CardContent>
      </Card>

      <Card className="gap-5 py-5" aria-labelledby="profile-avatar-heading">
        <CardHeader className="gap-1 px-5 py-0">
          <CardTitle>
            <h3 id="profile-avatar-heading" className="text-base font-semibold text-foreground">
              Avatar
            </h3>
          </CardTitle>
          <CardDescription>
            Upload a custom image or choose a generated avatar style.
          </CardDescription>
        </CardHeader>

        <CardContent className="flex flex-col gap-5 px-5 py-0">
          {error && (
            <Alert variant="destructive">
              <AlertCircle aria-hidden="true" focusable="false" />
              <AlertDescription>{error}</AlertDescription>
            </Alert>
          )}

          {statusMessage && !error && (
            <div
              role="status"
              className="flex items-center gap-2 rounded-[var(--radius-control)] border border-[var(--color-resolved-border)] bg-[var(--color-resolved-bg)] px-3 py-2 text-sm text-[var(--color-resolved-fg)]"
            >
              <CheckCircle2 className="size-4 shrink-0" aria-hidden="true" focusable="false" />
              <span>{statusMessage}</span>
            </div>
          )}

          <div className="flex flex-col gap-3">
            <div>
              <h4 className="text-sm font-semibold text-foreground">Custom image</h4>
              <p id={uploadHintId} className="mt-0.5 text-xs text-muted-foreground">
                PNG, JPEG, WebP, or GIF up to 2 MiB. Shown in place of the generated avatar.
              </p>
            </div>

            <div className="flex flex-wrap items-center gap-4">
              <UserAvatar
                seed={user.id}
                userId={user.id}
                variant={currentStyle}
                avatarUpdatedAt={user.avatar_updated_at}
                previewUrl={previewUrl}
                shape="circle"
                size={64}
                className="size-16"
              />

              <div className="flex flex-col gap-2">
                <input
                  ref={fileInputRef}
                  type="file"
                  accept="image/png,image/jpeg,image/webp,image/gif"
                  aria-label="Choose avatar image"
                  aria-describedby={uploadHintId}
                  onChange={handleFileSelect}
                  className="sr-only"
                />

                {selectedFile ? (
                  <>
                    <p className="font-mono text-xs text-muted-foreground">
                      {selectedFile.name} ({formatFileSize(selectedFile.size)})
                    </p>
                    <div className="flex flex-wrap items-center gap-2">
                      <Button
                        type="button"
                        size="sm"
                        disabled={busy}
                        onClick={() => void handleUpload()}
                        className="min-w-28"
                      >
                        <Upload className="size-3.5 shrink-0" aria-hidden="true" focusable="false" />
                        <span>{uploading ? 'Uploading...' : 'Upload Image'}</span>
                      </Button>
                      <Button
                        type="button"
                        variant="outline"
                        size="sm"
                        disabled={busy}
                        onClick={clearSelectedFile}
                      >
                        Cancel
                      </Button>
                    </div>
                  </>
                ) : (
                  <div className="flex flex-wrap items-center gap-2">
                    <Button
                      type="button"
                      variant="outline"
                      size="sm"
                      disabled={busy}
                      onClick={() => fileInputRef.current?.click()}
                    >
                      <ImagePlus
                        className="size-3.5 shrink-0"
                        aria-hidden="true"
                        focusable="false"
                      />
                      <span>{hasCustomImage ? 'Replace Image' : 'Choose Image'}</span>
                    </Button>
                    {hasCustomImage && (
                      <Button
                        type="button"
                        variant="outline"
                        size="sm"
                        disabled={busy}
                        onClick={() => void handleRemoveImage()}
                        className="border-[var(--color-critical-border)] text-[var(--color-critical-fg)] hover:border-destructive hover:bg-[var(--color-critical-bg)] hover:text-[var(--color-critical-fg)]"
                      >
                        <Trash2 className="size-3.5 shrink-0" aria-hidden="true" focusable="false" />
                        <span>{removing ? 'Removing...' : 'Remove Image'}</span>
                      </Button>
                    )}
                  </div>
                )}
              </div>
            </div>
          </div>

          <Separator />

          <div className="flex flex-col gap-3">
            <div>
              <h4 id={styleHeadingId} className="text-sm font-semibold text-foreground">
                Generated avatar style
              </h4>
              <p className="mt-0.5 text-xs text-muted-foreground">
                Used when no custom image is uploaded.
              </p>
            </div>

            <fieldset
              aria-labelledby={styleHeadingId}
              className="grid grid-cols-1 gap-3 sm:grid-cols-2"
            >
              <legend className="sr-only">Generated avatar style</legend>
              {AVATAR_STYLES.map((style) => {
                const selected = style === currentStyle;
                return (
                  <label
                    key={style}
                    className={cn(
                      'flex cursor-pointer items-center gap-3 rounded-[var(--radius-control)] border p-3 transition-colors has-[:focus-visible]:outline-none has-[:focus-visible]:ring-2 has-[:focus-visible]:ring-ring',
                      selected
                        ? 'border-[var(--color-accent-border)] bg-[var(--color-accent-soft)]'
                        : 'border-border bg-card hover:bg-muted',
                      savingStyle && 'pointer-events-none opacity-60',
                    )}
                  >
                    <input
                      type="radio"
                      name="avatar-style"
                      value={style}
                      checked={selected}
                      disabled={busy}
                      onChange={() => void handleSelectStyle(style)}
                      className="sr-only"
                    />
                    <UserAvatar seed={user.id} variant={style} size={44} className="size-11" />
                    <div className="flex min-w-0 flex-1 flex-col">
                      <span className="text-sm font-semibold text-foreground">
                        {AVATAR_STYLE_LABELS[style]}
                      </span>
                      <span className="text-xs text-muted-foreground">
                        {AVATAR_STYLE_DESCRIPTIONS[style]}
                      </span>
                    </div>
                  </label>
                );
              })}
            </fieldset>
          </div>
        </CardContent>
      </Card>

      {/* The server rejects password and MFA changes while impersonating. */}
      {!impersonatedBy && <ChangePasswordCard />}
      {!impersonatedBy && <TwoFactorCard />}

      {/* Super admins cannot connect apps. */}
      {user.role !== 'super_admin' && <ConnectedAppsCard key={user.id} />}

      {/* Super admins receive no ticket notifications. */}
      {user.role !== 'super_admin' && <NotificationPreferencesCard />}
    </section>
  );
}
