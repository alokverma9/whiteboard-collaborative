import { SignIn, SignUp } from "@clerk/react";
import { Link, Navigate } from "react-router";
import { Button } from "../components/ui/button";
import { useAuthSession } from "../lib/auth/auth-context";
import { AUTH_CONTENT } from "../lib/content/strings";

const CLERK_APPEARANCE = {
  variables: {
    colorPrimary: "var(--accent)",
    colorBackground: "var(--surface-1)",
    colorText: "var(--ink)",
    colorTextSecondary: "var(--ink-muted)",
    colorInputBackground: "var(--surface-2)",
    colorInputText: "var(--ink)",
    borderRadius: "8px",
  },
} as const;

function UnconfiguredAuthNotice({ title, subtitle }: { title: string; subtitle: string }) {
  return (
    <section className="mx-auto max-w-md px-4 py-16">
      <div className="rounded-lg border border-hairline bg-surface-1 p-6">
        <h1 className="type-h2 text-ink">{title}</h1>
        <p className="mt-2 type-body text-ink-muted">{subtitle}</p>
        <div
          role="status"
          className="mt-6 rounded-md border border-hairline-strong bg-surface-2 p-4"
        >
          <p className="type-body font-medium text-ink">{AUTH_CONTENT.notConfiguredTitle}</p>
          <p className="mt-1 type-caption text-ink-muted">{AUTH_CONTENT.notConfiguredDetail}</p>
        </div>
        <div className="mt-5">
          <Button variant="secondary" asChild>
            <Link to="/">{AUTH_CONTENT.backHome}</Link>
          </Button>
        </div>
      </div>
    </section>
  );
}

export function SignInPage() {
  const { isConfigured, isLoaded, isSignedIn } = useAuthSession();

  if (isLoaded && isSignedIn) {
    return <Navigate to="/boards" replace />;
  }

  if (!isConfigured) {
    return (
      <UnconfiguredAuthNotice
        title={AUTH_CONTENT.signInTitle}
        subtitle={AUTH_CONTENT.signInSubtitle}
      />
    );
  }

  return (
    <section className="mx-auto flex max-w-md flex-col items-center px-4 py-12">
      <h1 className="sr-only">{AUTH_CONTENT.signInTitle}</h1>
      <SignIn
        routing="path"
        path="/sign-in"
        signUpUrl="/sign-up"
        fallbackRedirectUrl="/boards"
        appearance={CLERK_APPEARANCE}
      />
    </section>
  );
}

export function SignUpPage() {
  const { isConfigured, isLoaded, isSignedIn } = useAuthSession();

  if (isLoaded && isSignedIn) {
    return <Navigate to="/boards" replace />;
  }

  if (!isConfigured) {
    return (
      <UnconfiguredAuthNotice
        title={AUTH_CONTENT.signUpTitle}
        subtitle={AUTH_CONTENT.signUpSubtitle}
      />
    );
  }

  return (
    <section className="mx-auto flex max-w-md flex-col items-center px-4 py-12">
      <h1 className="sr-only">{AUTH_CONTENT.signUpTitle}</h1>
      <SignUp
        routing="path"
        path="/sign-up"
        signInUrl="/sign-in"
        fallbackRedirectUrl="/boards"
        appearance={CLERK_APPEARANCE}
      />
    </section>
  );
}
