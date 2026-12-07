import { Slot } from "radix-ui";
import type { ButtonHTMLAttributes, Ref } from "react";

export type ButtonVariant = "primary" | "secondary" | "ghost" | "destructive";
export type ButtonSize = "sm" | "md" | "icon";

export interface ButtonProps extends ButtonHTMLAttributes<HTMLButtonElement> {
  variant?: ButtonVariant;
  size?: ButtonSize;
  asChild?: boolean;
  ref?: Ref<HTMLButtonElement>;
}

const VARIANT_CLASSES: Record<ButtonVariant, string> = {
  primary:
    "bg-accent text-on-accent hover:bg-accent-hover active:bg-accent-pressed border border-transparent",
  secondary: "bg-surface-1 text-ink border border-hairline hover:bg-surface-2 active:bg-surface-3",
  ghost:
    "bg-transparent text-ink-muted border border-transparent hover:bg-surface-2 hover:text-ink",
  destructive:
    "bg-danger-solid text-on-danger border border-transparent hover:opacity-90 active:opacity-85",
};

const SIZE_CLASSES: Record<ButtonSize, string> = {
  sm: "px-2.5 py-1.5 text-[13px] leading-[16px]",
  md: "px-[14px] py-2 type-button",
  icon: "h-10 w-10 sm:h-8 sm:w-8 p-0",
};

export function Button({
  variant = "primary",
  size = "md",
  asChild = false,
  className = "",
  type = "button",
  disabled,
  ref,
  ...rest
}: ButtonProps) {
  const Component = asChild ? Slot.Root : "button";
  const baseClasses =
    "inline-flex items-center justify-center gap-2 rounded-md font-medium transition-colors duration-[var(--duration-fast)] ease-[var(--ease-standard)] focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-accent disabled:pointer-events-none disabled:opacity-50 cursor-pointer select-none";

  return (
    <Component
      ref={ref}
      {...(!asChild ? { type, disabled } : {})}
      aria-disabled={disabled ? "true" : undefined}
      className={`${baseClasses} ${VARIANT_CLASSES[variant]} ${SIZE_CLASSES[size]} ${className}`.trim()}
      {...rest}
    />
  );
}
