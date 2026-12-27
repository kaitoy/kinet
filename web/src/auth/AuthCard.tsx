import type { ReactNode } from 'react';
import { Link } from 'react-router-dom';
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from '@/components/ui/card';
import { RetryAlert } from '@/components/ui/retry-alert';
import { KineticLogoMark, ThemeToggle } from '@/shared/DesignPrimitives';

/** Text link between the pages shown to visitors. */
export function AuthLink({ to, children }: { to: string; children: ReactNode }) {
  return (
    <Link to={to} className="font-medium text-primary underline-offset-4 hover:underline">
      {children}
    </Link>
  );
}

/** Centered card framing the pages shown to visitors: sign-in and the steps of sign-up. */
export function AuthCard({
  title,
  description,
  error,
  children,
  footer,
}: {
  title: string;
  description: ReactNode;
  /** Why the last submit failed, shown above the content. */
  error?: string | null;
  children: ReactNode;
  /** Rendered below the content, inside the card. */
  footer?: ReactNode;
}) {
  return (
    <main
      className="grid min-h-dvh place-items-center bg-background px-4 py-8 text-foreground"
      data-workspace="portal"
    >
      <Card className="w-full max-w-[26rem] gap-5 py-7" aria-labelledby="auth-heading">
        <CardHeader className="gap-2 px-7">
          <div className="mb-2 flex items-center justify-between gap-3">
            <div className="inline-flex items-center gap-2 text-lg leading-tight">
              <KineticLogoMark size={28} />
              <span className="font-sans font-bold tracking-tight text-foreground">kinet</span>
            </div>
            <ThemeToggle />
          </div>
          <CardTitle>
            <h1
              id="auth-heading"
              className="text-[1.625rem] leading-[1.3077] font-bold tracking-tight text-foreground"
            >
              {title}
            </h1>
          </CardTitle>
          <CardDescription className="text-[0.9375rem] leading-relaxed">
            {description}
          </CardDescription>
        </CardHeader>
        <CardContent className="space-y-5 px-7">
          {error && <RetryAlert message={error} />}
          {children}
        </CardContent>
        {footer}
      </Card>
    </main>
  );
}
