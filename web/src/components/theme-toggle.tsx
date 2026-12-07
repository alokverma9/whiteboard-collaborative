import { Moon, Sun } from "lucide-react";
import { useTheme } from "../lib/theme/theme-context";

export interface ThemeToggleProps {
  labelDark?: string;
  labelLight?: string;
  className?: string;
}

export function ThemeToggle({
  labelDark = "Switch to dark theme",
  labelLight = "Switch to light theme",
  className = "",
}: ThemeToggleProps) {
  const { resolvedTheme, toggleTheme } = useTheme();
  const isDark = resolvedTheme === "dark";
  const label = isDark ? labelLight : labelDark;

  return (
    <button
      type="button"
      onClick={toggleTheme}
      aria-label={label}
      title={label}
      className={`inline-flex h-8 w-8 items-center justify-center rounded-md border border-hairline bg-surface-1 text-ink-muted transition-colors duration-[var(--duration-fast)] hover:bg-surface-2 hover:text-ink focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-accent ${className}`}
    >
      {isDark ? (
        <Sun className="h-4 w-4" aria-hidden="true" />
      ) : (
        <Moon className="h-4 w-4" aria-hidden="true" />
      )}
    </button>
  );
}
