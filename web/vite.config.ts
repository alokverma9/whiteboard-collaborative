import tailwindcss from "@tailwindcss/vite";
import react from "@vitejs/plugin-react";
import type { Plugin } from "vite";
import { defineConfig } from "vitest/config";

function buildCsp(options: { isDev: boolean; includeFrameAncestors: boolean }): string {
  const scriptSrc = options.isDev
    ? "script-src 'self' 'unsafe-inline' https://*.clerk.accounts.dev https://challenges.cloudflare.com"
    : "script-src 'self' https://*.clerk.accounts.dev https://challenges.cloudflare.com";

  const connectSrc = options.isDev
    ? "connect-src 'self' http://localhost:8080 ws://localhost:8080 http://localhost:* ws://localhost:* http://127.0.0.1:* ws://127.0.0.1:* https://*.clerk.accounts.dev https://*.clerk.com"
    : "connect-src 'self' http://localhost:8080 ws://localhost:8080 https://*.clerk.accounts.dev https://*.clerk.com";

  const directives = [
    "default-src 'self'",
    scriptSrc,
    "style-src 'self' 'unsafe-inline'",
    "img-src 'self' data: https://img.clerk.com https://*.clerk.com",
    "font-src 'self'",
    connectSrc,
    "worker-src 'self' blob:",
    "frame-src 'self' https://challenges.cloudflare.com https://*.clerk.accounts.dev",
    "base-uri 'self'",
    "form-action 'self'",
    "object-src 'none'",
  ];

  if (options.includeFrameAncestors) {
    directives.push("frame-ancestors 'none'");
  }

  return directives.join("; ");
}

function buildSecurityHeaders(isDev: boolean): Record<string, string> {
  return {
    "Content-Security-Policy": buildCsp({ isDev, includeFrameAncestors: true }),
    "Strict-Transport-Security": "max-age=63072000; includeSubDomains",
    "X-Content-Type-Options": "nosniff",
    "X-Frame-Options": "DENY",
    "Referrer-Policy": "no-referrer",
    "Permissions-Policy": "camera=(), microphone=(), geolocation=(), payment=()",
    "Cross-Origin-Opener-Policy": "same-origin",
  };
}

function cspMetaBuildPlugin(): Plugin {
  const metaContent = buildCsp({ isDev: false, includeFrameAncestors: false });
  return {
    name: "inkroom-csp-meta",
    apply: "build",
    transformIndexHtml() {
      return [
        {
          tag: "meta",
          attrs: {
            "http-equiv": "Content-Security-Policy",
            content: metaContent,
          },
          injectTo: "head",
        },
      ];
    },
  };
}

export default defineConfig({
  plugins: [react(), tailwindcss(), cspMetaBuildPlugin()],
  assetsInclude: ["**/*.bin"],
  server: {
    headers: buildSecurityHeaders(true),
  },
  preview: {
    headers: buildSecurityHeaders(false),
  },
  build: {
    assetsInlineLimit: 0,
    rolldownOptions: {
      output: {
        codeSplitting: {
          groups: [
            { name: "vendor-clerk", test: /@clerk\// },
            { name: "vendor-query", test: /@tanstack\// },
            { name: "vendor-radix", test: /(radix-ui|@radix-ui\/)/ },
            { name: "vendor-react", test: /\/(react|react-dom|react-router)\// },
          ],
        },
      },
    },
  },
  test: {
    environment: "jsdom",
    setupFiles: ["./src/test-setup.ts"],
    exclude: ["e2e/**", "node_modules/**", "dist/**"],
  },
});
