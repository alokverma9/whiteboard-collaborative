import type { ReactNode } from "react";

export interface EmptyStateProps {
  icon: ReactNode;
  title: string;
  description: string;
  action?: ReactNode;
  className?: string;
}

export function EmptyState({ icon, title, description, action, className = "" }: EmptyStateProps) {
  return (
    <section
      className={`flex flex-col items-center justify-center rounded-lg border border-hairline bg-surface-1 px-6 py-12 text-center ${className}`.trim()}
    >
      <div
        className="mb-3 flex h-11 w-11 items-center justify-center rounded-lg border border-hairline bg-surface-2 text-ink-muted"
        aria-hidden="true"
      >
        {icon}
      </div>
      <h2 className="type-h3 text-ink">{title}</h2>
      <p className="mt-1 max-w-md type-body text-ink-muted">{description}</p>
      {action !== undefined && <div className="mt-5">{action}</div>}
    </section>
  );
}
