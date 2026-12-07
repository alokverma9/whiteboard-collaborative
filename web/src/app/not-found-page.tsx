import { Link } from "react-router";
import { Button } from "../components/ui/button";
import { NOT_FOUND_CONTENT } from "../lib/content/strings";

export function NotFoundPage() {
  return (
    <section className="mx-auto max-w-lg px-4 py-20 text-center sm:px-6">
      <h1 className="type-h1 text-ink">{NOT_FOUND_CONTENT.title}</h1>
      <p className="mt-3 type-body text-ink-muted">{NOT_FOUND_CONTENT.body}</p>
      <div className="mt-6 flex justify-center">
        <Button asChild>
          <Link to="/boards">{NOT_FOUND_CONTENT.button}</Link>
        </Button>
      </div>
    </section>
  );
}
