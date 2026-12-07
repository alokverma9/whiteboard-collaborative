import { APP_CONTENT } from "../lib/content/strings";

export function App() {
  return (
    <main className="min-h-screen flex items-center justify-center p-6">
      <div className="text-center">
        <h1 className="text-2xl font-semibold">{APP_CONTENT.title}</h1>
        <p className="mt-2 text-sm">{APP_CONTENT.tagline}</p>
      </div>
    </main>
  );
}
