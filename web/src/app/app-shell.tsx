import { Show, UserButton } from "@clerk/react";
import { PenTool } from "lucide-react";
import { Link, NavLink, Outlet } from "react-router";
import { ThemeToggle } from "../components/theme-toggle";
import { Button } from "../components/ui/button";
import { useAuthSession } from "../lib/auth/auth-context";
import { APP_CONTENT, NAV_CONTENT, WORKSPACE_CONTENT } from "../lib/content/strings";

function NavControls() {
  const { isConfigured, isSignedIn, displayName, signOut } = useAuthSession();

  if (!isSignedIn) {
    return (
      <div className="flex items-center gap-2">
        <Button variant="ghost" size="sm" asChild>
          <Link to="/sign-in">{NAV_CONTENT.signIn}</Link>
        </Button>
        <Button variant="primary" size="sm" asChild>
          <Link to="/sign-up">{NAV_CONTENT.signUp}</Link>
        </Button>
      </div>
    );
  }

  if (!isConfigured) {
    return (
      <div className="flex items-center gap-2">
        {displayName !== null && <span className="type-caption text-ink-muted">{displayName}</span>}
        <Button
          variant="ghost"
          size="sm"
          onClick={() => {
            void signOut();
          }}
        >
          {NAV_CONTENT.signOut}
        </Button>
      </div>
    );
  }

  return (
    <Show when="signed-in">
      <UserButton
        fallback={
          <Button
            variant="ghost"
            size="sm"
            onClick={() => {
              void signOut();
            }}
          >
            {NAV_CONTENT.signOut}
          </Button>
        }
      />
    </Show>
  );
}

export function AppShell() {
  const { isSignedIn } = useAuthSession();

  const navLinkClass = ({ isActive }: { isActive: boolean }) =>
    `rounded-md px-2.5 py-1.5 type-body font-medium transition-colors duration-[var(--duration-fast)] focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-accent ${
      isActive ? "bg-surface-2 text-ink" : "text-ink-muted hover:bg-surface-2 hover:text-ink"
    }`;

  return (
    <div className="min-h-screen bg-canvas text-ink">
      <a
        href="#main-content"
        className="sr-only focus:not-sr-only focus:fixed focus:top-2 focus:left-2 focus:z-50 focus:rounded-md focus:border focus:border-hairline focus:bg-surface-3 focus:px-3 focus:py-2 focus:type-body focus:text-ink"
      >
        {NAV_CONTENT.skipToContent}
      </a>

      <header className="sticky top-0 z-30 h-14 border-b border-hairline bg-canvas/95 backdrop-blur-xs">
        <div className="mx-auto flex h-full max-w-[1280px] items-center justify-between gap-4 px-4 sm:px-6">
          <div className="flex items-center gap-6">
            <Link
              to={isSignedIn ? "/boards" : "/"}
              className="inline-flex items-center gap-2 rounded-md type-body-lg font-semibold tracking-tight text-ink focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-accent"
            >
              <span className="flex h-7 w-7 items-center justify-center rounded-md border border-hairline bg-surface-1 text-accent">
                <PenTool className="h-4 w-4" aria-hidden="true" />
              </span>
              <span>{APP_CONTENT.title}</span>
            </Link>

            <nav aria-label="Primary" className="flex items-center gap-1">
              {isSignedIn && (
                <>
                  <NavLink to="/boards" className={navLinkClass}>
                    {NAV_CONTENT.boards}
                  </NavLink>
                  <NavLink to="/workspaces" className={navLinkClass}>
                    {WORKSPACE_CONTENT.navLabel}
                  </NavLink>
                </>
              )}
              <NavLink to="/pricing" className={navLinkClass}>
                {NAV_CONTENT.pricing}
              </NavLink>
            </nav>
          </div>

          <div className="flex items-center gap-2">
            <ThemeToggle labelDark={NAV_CONTENT.themeDark} labelLight={NAV_CONTENT.themeLight} />
            <NavControls />
          </div>
        </div>
      </header>

      <main id="main-content" className="min-h-[calc(100vh-3.5rem)]">
        <Outlet />
      </main>
    </div>
  );
}
