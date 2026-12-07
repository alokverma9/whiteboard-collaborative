import { Clock, Download, Layers, ShieldCheck, Undo2, WifiOff, Zap } from "lucide-react";
import { Link } from "react-router";
import { Badge } from "../../components/ui/badge";
import { Button } from "../../components/ui/button";
import { useAuthSession } from "../../lib/auth/auth-context";
import { LANDING_CONTENT } from "../../lib/content/strings";

const FEATURE_ICONS = [Zap, WifiOff, Undo2, ShieldCheck, Clock, Layers, Download] as const;

export function LandingPage() {
  const { isSignedIn } = useAuthSession();
  const startHref = isSignedIn ? "/boards" : "/sign-up";

  return (
    <div className="mx-auto max-w-[1280px] px-4 py-12 sm:px-6 lg:py-20">
      <section aria-labelledby="hero-heading" className="max-w-3xl">
        <h1 id="hero-heading" className="type-h1 sm:type-display text-ink">
          {LANDING_CONTENT.heroH1}
        </h1>
        <p className="mt-5 max-w-2xl type-body-lg text-ink-muted">{LANDING_CONTENT.heroSub}</p>
        <div className="mt-8 flex flex-wrap items-center gap-3">
          <Button variant="primary" asChild>
            <Link to={startHref}>{LANDING_CONTENT.primaryCta}</Link>
          </Button>
          <Button variant="secondary" asChild>
            <Link to="/pricing">{LANDING_CONTENT.secondaryCta}</Link>
          </Button>
        </div>
      </section>

      <section aria-labelledby="features-heading" className="mt-16 border-t border-hairline pt-12">
        <h2 id="features-heading" className="type-h2 text-ink">
          {LANDING_CONTENT.featuresHeading}
        </h2>
        <div className="mt-6 grid grid-cols-1 gap-4 md:grid-cols-2 lg:grid-cols-3">
          {LANDING_CONTENT.features.map((feature, index) => {
            const Icon = FEATURE_ICONS[index] ?? Zap;
            return (
              <article
                key={feature.title}
                className="flex flex-col justify-between rounded-lg border border-hairline bg-surface-1 p-5"
              >
                <div>
                  <div className="flex items-center justify-between gap-2">
                    <span className="flex h-8 w-8 items-center justify-center rounded-md border border-hairline bg-surface-2 text-ink-muted">
                      <Icon className="h-4 w-4" strokeWidth={1.5} aria-hidden="true" />
                    </span>
                    {"badge" in feature && <Badge variant="accent">{feature.badge}</Badge>}
                  </div>
                  <h3 className="mt-4 type-h3 text-ink">{feature.title}</h3>
                  <p className="mt-2 type-body text-ink-muted">{feature.body}</p>
                </div>
              </article>
            );
          })}
        </div>
      </section>

      <section className="mt-16 rounded-lg border border-hairline bg-surface-1 px-6 py-8 sm:flex sm:items-center sm:justify-between">
        <p className="type-h3 text-ink">{LANDING_CONTENT.closingCta}</p>
        <div className="mt-4 sm:mt-0 sm:shrink-0">
          <Button variant="primary" asChild>
            <Link to={startHref}>{LANDING_CONTENT.closingButton}</Link>
          </Button>
        </div>
      </section>

      <footer className="mt-16 flex flex-col items-start justify-between gap-4 border-t border-hairline pt-8 type-caption text-ink-subtle sm:flex-row sm:items-center">
        <p>{LANDING_CONTENT.footerText}</p>
        <nav aria-label="Footer" className="flex items-center gap-5">
          <a
            href="https://github.com/inkroom-dev/inkroom"
            target="_blank"
            rel="noreferrer"
            className="text-ink-muted hover:text-ink focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-accent"
          >
            {LANDING_CONTENT.footerLinks.github}
          </a>
          <Link
            to="/privacy#security"
            className="text-ink-muted hover:text-ink focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-accent"
          >
            {LANDING_CONTENT.footerLinks.security}
          </Link>
          <Link
            to="/privacy"
            className="text-ink-muted hover:text-ink focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-accent"
          >
            {LANDING_CONTENT.footerLinks.privacy}
          </Link>
        </nav>
      </footer>
    </div>
  );
}
