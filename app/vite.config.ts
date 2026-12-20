// SPDX-License-Identifier: GPL-3.0-or-later
import tailwindcss from "@tailwindcss/vite";
import react from "@vitejs/plugin-react";
import type { Plugin } from "vite";
import { configDefaults, defineConfig } from "vitest/config";

/** `vite --mode e2e` only (K-8.7): loads the IPC fake (e2e/fake) before the app, so the UI runs in a
 * browser without Tauri. Never part of the production build: `e2e/check-bundle.mjs` checks. */
function e2eFake(): Plugin {
  return {
    name: "kipple-e2e-fake",
    transformIndexHtml: {
      // "pre": before Vite bundles the page's scripts, so the injected one is bundled too.
      order: "pre",
      handler: () => [{ tag: "script", attrs: { type: "module", src: "/e2e/fake/install.ts" }, injectTo: "head-prepend" }],
    },
  };
}

// Tauri expects a fixed dev port (tauri.conf.json → build.devUrl).
export default defineConfig(({ mode }) => ({
  plugins: [react(), tailwindcss(), ...(mode === "e2e" ? [e2eFake()] : [])],
  clearScreen: false,
  server: {
    port: 1420,
    strictPort: true,
    watch: { ignored: ["**/src-tauri/**"] },
  },
  envPrefix: ["VITE_", "TAURI_ENV_"],
  build: {
    target: "es2022",
    sourcemap: false,
    // Never inline assets as data: URIs; the release CSP only allows 'self'.
    assetsInlineLimit: 0,
  },
  test: {
    environment: "jsdom",
    setupFiles: ["./src/test-setup.ts"],
    // findBy… waits up to 4 s each (test-setup.ts); a test with two of them must not hit
    // Vitest's 5 s default on a busy machine.
    testTimeout: 20_000,
    // The Playwright specs run in `pnpm e2e`, not here.
    exclude: [...configDefaults.exclude, "e2e/**/*.spec.ts"],
  },
}));
