import { AlertCircle, CheckCircle2, Info, X } from "lucide-react";
import { Toast as RadixToast } from "radix-ui";
import { useCallback, useMemo, useRef, useState, type ReactNode } from "react";
import {
  DEFAULT_TOAST_DURATION_MS,
  MAX_ACTIVE_TOASTS,
  ToastContext,
  type ToastInput,
  type ToastItem,
  type ToastVariant,
} from "./toast-context";

const VARIANT_ICON: Record<ToastVariant, typeof Info> = {
  default: Info,
  success: CheckCircle2,
  error: AlertCircle,
};

const VARIANT_ICON_COLOR: Record<ToastVariant, string> = {
  default: "text-accent",
  success: "text-success",
  error: "text-danger",
};

export interface ToastProviderProps {
  children: ReactNode;
}

export function ToastProvider({ children }: ToastProviderProps) {
  const [toasts, setToasts] = useState<ToastItem[]>([]);
  const nextIdRef = useRef(1);

  const dismissToast = useCallback((id: string) => {
    setToasts((prev) => prev.filter((item) => item.id !== id));
  }, []);

  const pushToast = useCallback((input: ToastInput) => {
    const id = `toast-${String(nextIdRef.current++)}`;
    const item: ToastItem = {
      ...input,
      id,
      variant: input.variant ?? "default",
    };
    setToasts((prev) => {
      const next = [...prev, item];
      return next.length > MAX_ACTIVE_TOASTS ? next.slice(next.length - MAX_ACTIVE_TOASTS) : next;
    });
    return id;
  }, []);

  const value = useMemo(() => ({ pushToast, dismissToast }), [pushToast, dismissToast]);

  return (
    <ToastContext.Provider value={value}>
      <RadixToast.Provider swipeDirection="down" duration={DEFAULT_TOAST_DURATION_MS}>
        {children}
        {toasts.map((toast) => {
          const Icon = VARIANT_ICON[toast.variant];
          const duration =
            toast.variant === "error"
              ? Number.POSITIVE_INFINITY
              : (toast.durationMs ?? DEFAULT_TOAST_DURATION_MS);

          return (
            <RadixToast.Root
              key={toast.id}
              open
              duration={duration}
              onOpenChange={(open) => {
                if (!open) {
                  dismissToast(toast.id);
                }
              }}
              className="flex items-center gap-3 rounded-lg border border-hairline bg-surface-3 px-4 py-3 text-ink shadow-[var(--menu-shadow)]"
            >
              <Icon
                className={`h-4 w-4 shrink-0 ${VARIANT_ICON_COLOR[toast.variant]}`}
                aria-hidden="true"
              />
              <div className="min-w-0 flex-1">
                <RadixToast.Title className="type-body font-medium text-ink">
                  {toast.title}
                </RadixToast.Title>
                {toast.description !== undefined && (
                  <RadixToast.Description className="mt-0.5 type-caption text-ink-muted">
                    {toast.description}
                  </RadixToast.Description>
                )}
              </div>
              {toast.action !== undefined && (
                <RadixToast.Action altText={toast.action.label} asChild>
                  <button
                    type="button"
                    onClick={toast.action.onClick}
                    className="rounded-md border border-hairline bg-surface-2 px-2.5 py-1 type-caption font-medium text-ink transition-colors duration-[var(--duration-fast)] hover:bg-surface-4 focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-accent cursor-pointer"
                  >
                    {toast.action.label}
                  </button>
                </RadixToast.Action>
              )}
              <RadixToast.Close
                aria-label="Dismiss notification"
                className="inline-flex h-7 w-7 shrink-0 items-center justify-center rounded-md text-ink-muted transition-colors duration-[var(--duration-fast)] hover:bg-surface-2 hover:text-ink focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-accent"
              >
                <X className="h-3.5 w-3.5" aria-hidden="true" />
              </RadixToast.Close>
            </RadixToast.Root>
          );
        })}
        <RadixToast.Viewport className="fixed bottom-4 left-1/2 z-50 flex w-[calc(100%-2rem)] max-w-md -translate-x-1/2 flex-col gap-2 outline-none" />
      </RadixToast.Provider>
    </ToastContext.Provider>
  );
}
