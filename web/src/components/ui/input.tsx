import { AlertCircle } from "lucide-react";
import { useId, type InputHTMLAttributes, type Ref } from "react";

export interface InputProps extends InputHTMLAttributes<HTMLInputElement> {
  label?: string;
  hint?: string;
  error?: string;
  ref?: Ref<HTMLInputElement>;
}

export function Input({ label, hint, error, id, className = "", ref, ...rest }: InputProps) {
  const generatedId = useId();
  const inputId = id ?? generatedId;
  const hintId = `${inputId}-hint`;
  const errorId = `${inputId}-error`;

  const describedByParts: string[] = [];
  if (hint !== undefined && hint.length > 0) {
    describedByParts.push(hintId);
  }
  if (error !== undefined && error.length > 0) {
    describedByParts.push(errorId);
  }
  const describedBy = describedByParts.length > 0 ? describedByParts.join(" ") : undefined;
  const hasError = error !== undefined && error.length > 0;

  return (
    <div className="flex flex-col gap-1.5">
      {label !== undefined && (
        <label htmlFor={inputId} className="type-body font-medium text-ink">
          {label}
        </label>
      )}
      <input
        ref={ref}
        id={inputId}
        aria-invalid={hasError ? "true" : undefined}
        aria-describedby={describedBy}
        className={`w-full rounded-md border bg-surface-1 px-3 py-2 type-body text-ink placeholder:text-ink-subtle transition-colors duration-[var(--duration-fast)] focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-accent disabled:cursor-not-allowed disabled:opacity-50 ${
          hasError ? "border-danger" : "border-hairline-strong"
        } ${className}`.trim()}
        {...rest}
      />
      {hint !== undefined && hint.length > 0 && !hasError && (
        <p id={hintId} className="type-caption text-ink-subtle">
          {hint}
        </p>
      )}
      {hasError && (
        <p id={errorId} role="alert" className="flex items-center gap-1.5 type-caption text-danger">
          <AlertCircle className="h-3.5 w-3.5 shrink-0" aria-hidden="true" />
          <span>{error}</span>
        </p>
      )}
    </div>
  );
}
