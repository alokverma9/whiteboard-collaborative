import type { ReactNode } from "react";

export type BadgeVariant = "default" | "accent" | "success" | "warning" | "danger";

export interface BadgeProps {
  variant?: BadgeVariant;
  icon?: ReactNode;
  children: ReactNode;
  className?: string;
}

const VARIANT_CLASSES: Record<BadgeVariant, string> = {
  default: "bg-surface-2 text-ink-muted border-hairline",
  accent: "bg-accent-tint text-ink border-accent/40",
  success: "bg-surface-2 text-success border-success/40",
  warning: "bg-surface-2 text-warning border-warning/40",
  danger: "bg-surface-2 text-danger border-danger/40",
};

export function Badge({ variant = "default", icon, children, className = "" }: BadgeProps) {
  return (
    <span
      className={`inline-flex items-center gap-1 rounded-pill border px-2 py-[2px] type-caption font-medium ${VARIANT_CLASSES[variant]} ${className}`.trim()}
    >
      {icon !== undefined && <span aria-hidden="true">{icon}</span>}
      <span>{children}</span>
    </span>
  );
}
