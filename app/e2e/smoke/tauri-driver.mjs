#!/usr/bin/env node
// SPDX-License-Identifier: GPL-3.0-or-later
//
// K-8.7 smoke test of the real app through `tauri-driver` (WebDriver): launch the debug build and
// wait for the main window to show the onboarding welcome or the Overview heading. No WebDriver
// client library: the protocol is a handful of JSON requests.
//
//   tauri-driver &   # listens on 127.0.0.1:4444 (needs WebKitWebDriver on Linux, msedgedriver on Windows)
//   node app/e2e/smoke/tauri-driver.mjs <path to the kipple binary> [screenshot.png]
import { readFileSync, writeFileSync } from "node:fs";

const [application, screenshot = "tauri-driver-smoke.png"] = process.argv.slice(2);
if (!application) {
  console.error("usage: tauri-driver.mjs <path to the app binary> [screenshot.png]");
  process.exit(2);
}
const DRIVER = process.env.TAURI_DRIVER_URL ?? "http://127.0.0.1:4444";
const TIMEOUT_MS = 60_000;
// The W3C key of an element reference.
const ELEMENT = "element-6066-11e4-a52e-4f735466cecf";

const en = JSON.parse(readFileSync(new URL("../../../locales/en/app.json", import.meta.url), "utf8"));
const expected = [en["onboarding.welcome.title"], en["nav.overview"]];

async function wd(method, path, body) {
  const response = await fetch(`${DRIVER}${path}`, {
    method,
    headers: { "content-type": "application/json" },
    body: body === undefined ? undefined : JSON.stringify(body),
  });
  const json = await response.json().catch(() => ({}));
  if (!response.ok) throw new Error(`${method} ${path}: ${response.status} ${JSON.stringify(json.value ?? json)}`);
  return json.value;
}

const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));

/** The driver may still be starting when this runs. */
async function waitForDriver() {
  const end = Date.now() + TIMEOUT_MS;
  for (;;) {
    try {
      return await wd("GET", "/status");
    } catch (error) {
      if (Date.now() > end) throw error;
      await sleep(500);
    }
  }
}

await waitForDriver();
const session = await wd("POST", "/session", {
  capabilities: { alwaysMatch: { "tauri:options": { application } }, firstMatch: [{}] },
});
const id = session.sessionId;
let heading = "";
try {
  const end = Date.now() + TIMEOUT_MS;
  while (!expected.includes(heading)) {
    if (Date.now() > end) throw new Error(`no expected heading after ${TIMEOUT_MS} ms; last seen: ${JSON.stringify(heading)}`);
    await sleep(500);
    const found = await wd("POST", `/session/${id}/elements`, { using: "css selector", value: "h1" }).catch(() => []);
    const texts = await Promise.all(found.map((el) => wd("GET", `/session/${id}/element/${el[ELEMENT]}/text`).catch(() => "")));
    heading = texts.find((t) => expected.includes(t.trim()))?.trim() ?? texts[0] ?? "";
  }
  console.log(`tauri-driver smoke OK: main window shows "${heading}"`);
} finally {
  const png = await wd("GET", `/session/${id}/screenshot`).catch(() => null);
  if (png) writeFileSync(screenshot, Buffer.from(png, "base64"));
  await wd("DELETE", `/session/${id}`).catch(() => {});
}
