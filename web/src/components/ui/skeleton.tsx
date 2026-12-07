import type { HTMLAttributes } from "react";

export type SkeletonProps = HTMLAttributes<HTMLDivElement>;

export function Skeleton({ className = "", ...rest }: SkeletonProps) {
  return (
    <div
      aria-hidden="true"
      className={`inkroom-skeleton rounded-md bg-surface-2 ${className}`.trim()}
      {...rest}
    />
  );
}
