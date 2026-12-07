import { AlertCircle, ChevronDown } from "lucide-react";
import { useState } from "react";
import { describeApiError } from "../lib/api/error-messages";
import { ERROR_CONTENT, NAV_CONTENT } from "../lib/content/strings";
import { Button } from "./ui/button";

export interface ErrorBannerProps {
  error: unknown;
  onRetry?: () => void;
  className?: string;
}

export function ErrorBanner({ error, onRetry, className = "" }: ErrorBannerProps) {
  const [detailsOpen, setDetailsOpen] = useState(false);
  const { message, requestId } = describeApiError(error);

  return (
    <div
      role="alert"
      className={`rounded-lg border border-danger/40 bg-surface-1 p-4 text-ink ${className}`.trim()}
    >
      <div className="flex flex-col gap-3 sm:flex-row sm:items-center sm:justify-between">
        <div className="flex items-start gap-2.5">
          <AlertCircle className="mt-0.5 h-4 w-4 shrink-0 text-danger" aria-hidden="true" />
          <div>
            <p className="type-body text-ink">{message}</p>
            {requestId !== undefined && (
              <div className="mt-1.5">
                <button
                  type="button"
                  aria-expanded={detailsOpen}
                  onClick={() => {
                    setDetailsOpen((prev) => !prev);
                  }}
                  className="inline-flex items-center gap-1 type-caption text-ink-subtle hover:text-ink focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-accent cursor-pointer"
                >
                  <span>{ERROR_CONTENT.detailsToggle}</span>
                  <ChevronDown
                    className={`h-3 w-3 transition-transform duration-[var(--duration-fast)] ${
                      detailsOpen ? "rotate-180" : ""
                    }`}
                    aria-hidden="true"
                  />
                </button>
                {detailsOpen && (
                  <p className="mt-1 type-mono text-ink-muted">
                    {ERROR_CONTENT.requestIdLabel}: {requestId}
                  </p>
                )}
              </div>
            )}
          </div>
        </div>
        {onRetry !== undefined && (
          <Button variant="secondary" size="sm" onClick={onRetry}>
            {NAV_CONTENT.retry}
          </Button>
        )}
      </div>
    </div>
  );
}
