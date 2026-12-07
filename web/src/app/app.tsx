import { ThemeToggle } from "../components/theme-toggle";
import { APP_CONTENT } from "../lib/content/strings";
import { ThemeProvider } from "../lib/theme/theme-provider";

export function App() {
  return (
    <ThemeProvider>
      <main className="min-h-screen flex items-center justify-center bg-canvas p-6 text-ink">
        <div className="text-center">
          <h1 className="type-h1">{APP_CONTENT.title}</h1>
          <p className="mt-2 type-body text-ink-muted">{APP_CONTENT.tagline}</p>
          <div className="mt-4 flex justify-center">
            <ThemeToggle />
          </div>
        </div>
      </main>
    </ThemeProvider>
  );
}
