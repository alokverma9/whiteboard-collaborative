import { Link, useParams } from "react-router";
import { z } from "zod";
import { NotFoundPage } from "../../app/not-found-page";
import { Badge } from "../../components/ui/badge";
import { Button } from "../../components/ui/button";
import { EDITOR_PLACEHOLDER_CONTENT } from "../../lib/content/strings";

const BoardIdParamSchema = z.uuid();

export function BoardPlaceholderPage() {
  const { id } = useParams();
  const parsed = BoardIdParamSchema.safeParse(id);

  if (!parsed.success) {
    return <NotFoundPage />;
  }

  return (
    <section className="mx-auto max-w-3xl px-4 py-12 sm:px-6">
      <div className="rounded-lg border border-hairline bg-surface-1 p-6">
        <Badge variant="accent">{EDITOR_PLACEHOLDER_CONTENT.statusChip}</Badge>
        <h1 className="mt-4 type-h1 text-ink">{EDITOR_PLACEHOLDER_CONTENT.heading}</h1>
        <p className="mt-2 type-body text-ink-muted">{EDITOR_PLACEHOLDER_CONTENT.description}</p>
        <p className="mt-4 type-mono text-ink-subtle">
          {EDITOR_PLACEHOLDER_CONTENT.boardIdLabel}: {parsed.data}
        </p>
        <div className="mt-6">
          <Button variant="secondary" asChild>
            <Link to="/boards">{EDITOR_PLACEHOLDER_CONTENT.backToBoards}</Link>
          </Button>
        </div>
      </div>
    </section>
  );
}
