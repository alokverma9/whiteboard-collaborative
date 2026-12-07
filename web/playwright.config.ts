import { defineConfig, devices } from "@playwright/test";

declare const process: { readonly env: Readonly<Record<string, string | undefined>> };

const isCi = Boolean(process.env["CI"]);
const syntheticClerkKey = ["pk", "test", btoa("inkroom.clerk.accounts.dev$")].join("_");

export default defineConfig({
  testDir: "./e2e",
  fullyParallel: true,
  forbidOnly: isCi,
  retries: isCi ? 1 : 0,
  reporter: "list",
  use: {
    baseURL: "http://127.0.0.1:4173",
    trace: "on-first-retry",
  },
  projects: [
    {
      name: "chromium",
      use: { ...devices["Desktop Chrome"] },
    },
  ],
  webServer: {
    command: "pnpm build && pnpm preview --host 127.0.0.1 --port 4173 --strictPort",
    url: "http://127.0.0.1:4173",
    reuseExistingServer: !isCi,
    env: {
      VITE_CLERK_PUBLISHABLE_KEY: syntheticClerkKey,
      VITE_API_URL: "http://127.0.0.1:4173",
    },
  },
});
