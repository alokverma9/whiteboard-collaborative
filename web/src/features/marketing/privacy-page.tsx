import { Link } from "react-router";
import { Button } from "../../components/ui/button";
import { AUTH_CONTENT, LANDING_CONTENT, LEGAL_CONTENT } from "../../lib/content/strings";

export function PrivacyPage() {
  return (
    <div className="mx-auto max-w-3xl px-4 py-12 sm:px-6">
      <h1 className="type-h1 text-ink">{LANDING_CONTENT.footerLinks.privacy}</h1>

      <section className="mt-6 rounded-lg border border-hairline bg-surface-1 p-6">
        <p className="type-body text-ink-muted">{LEGAL_CONTENT.privacy}</p>
        <p className="mt-4 type-body text-ink-muted">{LEGAL_CONTENT.terms}</p>
      </section>

      <section id="security" className="mt-6 rounded-lg border border-hairline bg-surface-1 p-6">
        <h2 className="type-h3 text-ink">{LANDING_CONTENT.footerLinks.security}</h2>
        <p className="mt-2 type-body text-ink-muted">{LANDING_CONTENT.footerText}</p>
      </section>

      <div className="mt-8">
        <Button variant="secondary" asChild>
          <Link to="/">{AUTH_CONTENT.backHome}</Link>
        </Button>
      </div>
    </div>
  );
}
