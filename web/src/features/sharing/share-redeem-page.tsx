import { useQueryClient } from "@tanstack/react-query";
import { AlertCircle } from "lucide-react";
import { useCallback, useEffect, useState } from "react";
import { Link, useNavigate, useParams } from "react-router";
import { ErrorBanner } from "../../components/error-banner";
import { Button } from "../../components/ui/button";
import { Skeleton } from "../../components/ui/skeleton";
import { useApi } from "../../lib/api/api-context";
import { ApiError, type ApiClient } from "../../lib/api/client";
import type { Board } from "../../lib/api/types";
import { ERROR_CONTENT, SHARE_CONTENT } from "../../lib/content/strings";

const MAX_REDEEM_TOKEN_LEN = 256;
const MAX_INFLIGHT_REDEEMS = 32;

const inflightRedeems = new Map<string, Promise<Board>>();

function redeemOnce(api: ApiClient, token: string): Promise<Board> {
  const existing = inflightRedeems.get(token);
  if (existing !== undefined) {
    return existing;
  }
  if (inflightRedeems.size >= MAX_INFLIGHT_REDEEMS) {
    const oldestKey = inflightRedeems.keys().next().value;
    if (oldestKey !== undefined) {
      inflightRedeems.delete(oldestKey);
    }
  }
  const promise = api.redeemShareLink(token).finally(() => {
    inflightRedeems.delete(token);
  });
  inflightRedeems.set(token, promise);
  return promise;
}

export function ShareRedeemPage() {
  const { token } = useParams();
  const api = useApi();
  const navigate = useNavigate();
  const queryClient = useQueryClient();

  const [error, setError] = useState<unknown>(null);
  const [attempt, setAttempt] = useState(0);

  const trimmedToken = token?.trim() ?? "";
  const isTokenMalformed = trimmedToken.length === 0 || trimmedToken.length > MAX_REDEEM_TOKEN_LEN;

  const runRedeem = useCallback(() => {
    setError(null);
    setAttempt((n) => n + 1);
  }, []);

  useEffect(() => {
    if (isTokenMalformed) {
      return;
    }

    let cancelled = false;

    void redeemOnce(api, trimmedToken)
      .then((board) => {
        if (cancelled) {
          return;
        }
        void queryClient.invalidateQueries({ queryKey: ["boards"] });
        void navigate(`/b/${board.id}`, { replace: true });
      })
      .catch((err: unknown) => {
        if (cancelled) {
          return;
        }
        setError(err);
      });

    return () => {
      cancelled = true;
    };
  }, [api, isTokenMalformed, navigate, queryClient, trimmedToken, attempt]);

  if (isTokenMalformed) {
    return (
      <section className="mx-auto max-w-lg px-4 py-12">
        <div
          role="alert"
          className="rounded-lg border border-hairline bg-surface-1 p-6 shadow-[var(--menu-shadow)]"
        >
          <div className="flex items-start gap-3">
            <AlertCircle className="mt-0.5 h-5 w-5 shrink-0 text-danger" aria-hidden="true" />
            <div className="space-y-3">
              <h1 className="type-h3 text-ink">{SHARE_CONTENT.redeem.invalidTitle}</h1>
              <p className="type-body text-ink-muted">{ERROR_CONTENT.linkInvalid}</p>
              <Button asChild size="sm" variant="secondary">
                <Link to="/boards">{SHARE_CONTENT.redeem.goToBoards}</Link>
              </Button>
            </div>
          </div>
        </div>
      </section>
    );
  }

  if (error !== null) {
    const isInvalidOrMissing =
      error instanceof ApiError &&
      (error.status === 404 || error.code === "not_found" || error.code === "validation_failed");
    const isCollaboratorLimit =
      error instanceof ApiError && (error.status === 402 || error.code === "plan_limit_reached");

    if (isInvalidOrMissing || isCollaboratorLimit) {
      return (
        <section className="mx-auto max-w-lg px-4 py-12">
          <div
            role="alert"
            className="rounded-lg border border-hairline bg-surface-1 p-6 shadow-[var(--menu-shadow)]"
          >
            <div className="flex items-start gap-3">
              <AlertCircle className="mt-0.5 h-5 w-5 shrink-0 text-danger" aria-hidden="true" />
              <div className="space-y-3">
                <h1 className="type-h3 text-ink">
                  {isCollaboratorLimit
                    ? SHARE_CONTENT.redeem.limitTitle
                    : SHARE_CONTENT.redeem.invalidTitle}
                </h1>
                <p className="type-body text-ink-muted">
                  {isCollaboratorLimit
                    ? ERROR_CONTENT.collaboratorLimitReached
                    : ERROR_CONTENT.linkInvalid}
                </p>
                <Button asChild size="sm" variant="secondary">
                  <Link to="/boards">{SHARE_CONTENT.redeem.goToBoards}</Link>
                </Button>
              </div>
            </div>
          </div>
        </section>
      );
    }

    return (
      <section className="mx-auto max-w-lg space-y-4 px-4 py-12">
        <ErrorBanner error={error} onRetry={runRedeem} />
        <Button asChild size="sm" variant="secondary">
          <Link to="/boards">{SHARE_CONTENT.redeem.goToBoards}</Link>
        </Button>
      </section>
    );
  }

  return (
    <section
      className="mx-auto max-w-lg px-4 py-12"
      aria-label={SHARE_CONTENT.redeem.title}
      aria-busy="true"
    >
      <div className="space-y-4 rounded-lg border border-hairline bg-surface-1 p-6">
        <h1 className="type-h3 text-ink">{SHARE_CONTENT.redeem.title}</h1>
        <p className="type-body text-ink-muted">{SHARE_CONTENT.redeem.subtitle}</p>
        <Skeleton className="h-10 w-full" />
        <Skeleton className="h-8 w-40" />
      </div>
    </section>
  );
}
