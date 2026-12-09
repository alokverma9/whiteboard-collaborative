import { useMutation, useQuery } from "@tanstack/react-query";
import { Check } from "lucide-react";
import { useState } from "react";
import { Link, useNavigate } from "react-router";
import { ErrorBanner } from "../../components/error-banner";
import { Button } from "../../components/ui/button";
import { Skeleton } from "../../components/ui/skeleton";
import { useApi } from "../../lib/api/api-context";
import type { PlanLimits, PlanTier } from "../../lib/api/types";
import { useAuthSession } from "../../lib/auth/auth-context";
import { BILLING_CONTENT, PRICING_CONTENT } from "../../lib/content/strings";

function buildBullets(plan: PlanLimits): string[] {
  if (plan.tier === "enterprise") {
    return [...PRICING_CONTENT.bullets.enterpriseBullets];
  }

  const bullets: string[] = [];
  bullets.push(
    plan.maxBoards === null
      ? PRICING_CONTENT.bullets.unlimitedBoards
      : PRICING_CONTENT.bullets.maxBoards(plan.maxBoards),
  );
  bullets.push(
    plan.maxCollaboratorsPerBoard === null
      ? PRICING_CONTENT.bullets.configurableCollaborators
      : PRICING_CONTENT.bullets.maxCollaborators(plan.maxCollaboratorsPerBoard),
  );
  bullets.push(
    plan.maxObjectsPerBoard === null
      ? PRICING_CONTENT.bullets.configurableObjects
      : PRICING_CONTENT.bullets.maxObjects(plan.maxObjectsPerBoard),
  );
  bullets.push(PRICING_CONTENT.bullets.exportFormats(plan.exportFormats));

  if (plan.workspacesEnabled) {
    bullets.push(PRICING_CONTENT.bullets.workspacesAndAudit);
  }
  if (plan.versionHistoryDays !== null) {
    bullets.push(PRICING_CONTENT.bullets.versionHistory(plan.versionHistoryDays));
  }
  return bullets;
}

export function PricingPage() {
  const api = useApi();
  const navigate = useNavigate();
  const { isSignedIn } = useAuthSession();
  const [selectedWorkspaceId, setSelectedWorkspaceId] = useState<string>("");

  const { data, isLoading, isError, error, refetch } = useQuery({
    queryKey: ["plans"],
    queryFn: ({ signal }) => api.getPlans(signal),
  });

  const meQuery = useQuery({
    queryKey: ["me"],
    queryFn: ({ signal }) => api.getMe(signal),
    enabled: isSignedIn,
  });

  const workspacesQuery = useQuery({
    queryKey: ["workspaces"],
    queryFn: ({ signal }) => api.listWorkspaces(signal),
    enabled: isSignedIn,
  });

  const checkoutMutation = useMutation({
    mutationFn: (vars: {
      plan: "pro" | "team";
      subject: { type: "user" | "workspace"; id: string };
    }) => api.createCheckoutSession(vars),
    onSuccess: (res) => {
      window.location.assign(res.url);
    },
  });

  const portalMutation = useMutation({
    mutationFn: () => api.createPortalSession(),
    onSuccess: (res) => {
      window.location.assign(res.url);
    },
  });

  const actionHref = isSignedIn ? "/boards" : "/sign-up";
  const adminWorkspaces = (workspacesQuery.data ?? []).filter((ws) => ws.myRole === "admin");
  const effectiveWorkspaceId = selectedWorkspaceId || adminWorkspaces[0]?.id || "";

  function renderPlanCta(tier: PlanTier, isFeatured: boolean) {
    const copy = PRICING_CONTENT.tiers[tier];
    if (!isSignedIn || tier === "free" || tier === "enterprise") {
      return (
        <Button variant={isFeatured ? "primary" : "secondary"} className="w-full" asChild>
          <Link to={actionHref}>{copy.cta}</Link>
        </Button>
      );
    }

    if (tier === "pro") {
      const isCurrentPro = meQuery.data?.plan === "pro" || meQuery.data?.plan === "team";
      if (isCurrentPro) {
        return (
          <Button
            variant="secondary"
            className="w-full"
            disabled={portalMutation.isPending}
            onClick={() => {
              portalMutation.mutate();
            }}
          >
            {portalMutation.isPending
              ? BILLING_CONTENT.openingPortal
              : BILLING_CONTENT.manageBilling}
          </Button>
        );
      }

      return (
        <Button
          variant="primary"
          className="w-full"
          disabled={checkoutMutation.isPending || meQuery.data === undefined}
          onClick={() => {
            if (meQuery.data !== undefined) {
              checkoutMutation.mutate({
                plan: "pro",
                subject: { type: "user", id: meQuery.data.id },
              });
            }
          }}
        >
          {checkoutMutation.isPending ? BILLING_CONTENT.openingCheckout : copy.cta}
        </Button>
      );
    }

    return (
      <div className="space-y-2">
        {adminWorkspaces.length > 0 && (
          <label className="block type-caption text-ink-muted">
            <span>{BILLING_CONTENT.selectWorkspaceLabel}</span>
            <select
              value={effectiveWorkspaceId}
              onChange={(e) => {
                setSelectedWorkspaceId(e.target.value);
              }}
              className="mt-1 h-9 w-full rounded-md border border-hairline bg-surface-2 px-2.5 type-body text-ink"
            >
              {adminWorkspaces.map((ws) => (
                <option key={ws.id} value={ws.id}>
                  {ws.name}
                </option>
              ))}
            </select>
          </label>
        )}
        <Button
          variant="secondary"
          className="w-full"
          disabled={checkoutMutation.isPending}
          onClick={() => {
            if (!effectiveWorkspaceId) {
              void navigate("/workspaces");
              return;
            }
            checkoutMutation.mutate({
              plan: "team",
              subject: { type: "workspace", id: effectiveWorkspaceId },
            });
          }}
        >
          {checkoutMutation.isPending ? BILLING_CONTENT.openingCheckout : copy.cta}
        </Button>
      </div>
    );
  }

  return (
    <div className="mx-auto max-w-[1280px] px-4 py-12 sm:px-6 lg:py-16">
      <header className="max-w-2xl">
        <h1 className="type-h1 text-ink">{PRICING_CONTENT.heading}</h1>
        <p className="mt-3 type-body-lg text-ink-muted">{PRICING_CONTENT.subheading}</p>
      </header>

      {(checkoutMutation.isError || portalMutation.isError) && (
        <div className="mt-6">
          <ErrorBanner error={checkoutMutation.error ?? portalMutation.error} />
        </div>
      )}

      {isLoading && (
        <div
          aria-label={PRICING_CONTENT.loadingPlans}
          aria-busy="true"
          className="mt-10 grid grid-cols-1 gap-4 md:grid-cols-2 lg:grid-cols-4"
        >
          {Array.from({ length: 4 }, (_, index) => (
            <div key={index} className="rounded-lg border border-hairline bg-surface-1 p-6">
              <Skeleton className="h-5 w-20" />
              <Skeleton className="mt-4 h-8 w-28" />
              <Skeleton className="mt-3 h-4 w-full" />
              <div className="mt-6 space-y-2.5">
                <Skeleton className="h-4 w-5/6" />
                <Skeleton className="h-4 w-4/5" />
                <Skeleton className="h-4 w-3/4" />
              </div>
              <Skeleton className="mt-8 h-9 w-full" />
            </div>
          ))}
        </div>
      )}

      {isError && (
        <div className="mt-10">
          <ErrorBanner
            error={error}
            onRetry={() => {
              void refetch();
            }}
          />
        </div>
      )}

      {data !== undefined && (
        <div className="mt-10 grid grid-cols-1 gap-4 md:grid-cols-2 lg:grid-cols-4">
          {data.plans.map((plan) => {
            const copy = PRICING_CONTENT.tiers[plan.tier];
            const isFeatured = plan.tier === "pro";
            const bullets = buildBullets(plan);

            return (
              <article
                key={plan.tier}
                className={`flex flex-col justify-between rounded-lg border p-6 ${
                  isFeatured
                    ? "border-hairline border-t-2 border-t-accent bg-surface-2"
                    : "border-hairline bg-surface-1"
                }`}
              >
                <div>
                  <h2 className="type-h3 text-ink">{copy.name}</h2>
                  <p className="mt-3 type-h2 text-ink">{copy.price}</p>
                  <p className="mt-2 type-body text-ink-muted">{copy.tagline}</p>
                  <ul className="mt-6 space-y-2.5">
                    {bullets.map((bullet) => (
                      <li key={bullet} className="flex items-start gap-2 type-body text-ink-muted">
                        <Check
                          className="mt-0.5 h-4 w-4 shrink-0 text-accent"
                          strokeWidth={1.75}
                          aria-hidden="true"
                        />
                        <span>{bullet}</span>
                      </li>
                    ))}
                  </ul>
                </div>

                <div className="mt-8">{renderPlanCta(plan.tier, isFeatured)}</div>
              </article>
            );
          })}
        </div>
      )}

      <p className="mt-8 type-caption text-ink-subtle">{PRICING_CONTENT.note}</p>
    </div>
  );
}
