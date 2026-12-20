// SPDX-License-Identifier: GPL-3.0-or-later
// K-8.7: the UI end to end in real browser engines, with the Tauri IPC replaced by the in-memory
// fake in e2e/fake. WebKit is the engine of the macOS and Linux app; Chromium stands in for
// WebView2 on Windows.
import { fileURLToPath } from "node:url";

import { defineConfig, devices } from "@playwright/test";

// Not Vite's default preview port, and one per checkout: two worktrees running the suite at once
// on one port would race while building, and the loser's tests would load the winner's (older)
// build. KIPPLE_E2E_PORT overrides it.
const PORT = Number(process.env.KIPPLE_E2E_PORT) || 4700 + (hash(fileURLToPath(import.meta.url)) % 1000);

function hash(text: string): number {
  let h = 0;
  for (const c of text) h = (h * 31 + c.charCodeAt(0)) >>> 0;
  return h;
}

export default defineConfig({
  testDir: ".",
  testMatch: "**/*.spec.ts",
  outputDir: "../test-results",
  fullyParallel: true,
  forbidOnly: !!process.env.CI,
  retries: process.env.CI ? 1 : 0,
  reporter: process.env.CI ? [["list"], ["html", { open: "never", outputFolder: "../playwright-report" }]] : "list",
  use: {
    baseURL: `http://127.0.0.1:${PORT}`,
    viewport: { width: 1280, height: 800 },
    locale: "en-US",
    trace: "retain-on-failure",
  },
  projects: [
    { name: "chromium", use: { ...devices["Desktop Chrome"], viewport: { width: 1280, height: 800 } } },
    { name: "webkit", use: { ...devices["Desktop Safari"], viewport: { width: 1280, height: 800 } } },
  ],
  webServer: {
    // The e2e build (with the fake), proven to have it, served like a release build.
    command: `pnpm exec vite build --mode e2e --outDir e2e/.dist --emptyOutDir && node e2e/check-bundle.mjs e2e/.dist present && pnpm exec vite preview --outDir e2e/.dist --port ${PORT} --strictPort --host 127.0.0.1`,
    cwd: "..",
    url: `http://127.0.0.1:${PORT}`,
    // Always a fresh e2e build: a server left running would serve an old fake.
    reuseExistingServer: false,
    timeout: 120_000,
  },
});
