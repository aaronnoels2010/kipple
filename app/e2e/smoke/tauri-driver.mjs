#!/usr/bin/env node
// SPDX-License-Identifier: GPL-3.0-or-later
//
// K-8.7 smoke test of the real app through `tauri-driver` (WebDriver): launch the debug build and
// wait for the main window to show the onboarding welcome or the Overview heading. No WebDriver
// client library: the protocol is a handful of JSON requests.
//
//   tauri-driver &   # listens on 127.0.0.1:4444 (needs WebKitWebDriver on Linux, msedgedriver on Windows)
//   node app/e2e/smoke/tauri-driver.mjs <path to the kipple binary> [screenshot.png]
//
// When the session is slow to start or the test fails, it prints what CI needs to tell why: the
// app, webview and driver processes with their command lines, any DevToolsActivePort file
// (Windows), the app's own log, and the native driver's log if NATIVE_DRIVER_LOG names one. The
// app logs are also copied to ./tauri-driver-diagnostics for the CI artifact.
import { execFile } from "node:child_process";
import { copyFileSync, existsSync, mkdirSync, readdirSync, readFileSync, writeFileSync } from "node:fs";
import { homedir } from "node:os";
import { join, resolve } from "node:path";

const [binary, screenshot = "tauri-driver-smoke.png"] = process.argv.slice(2);
if (!binary) {
  console.error("usage: tauri-driver.mjs <path to the app binary> [screenshot.png]");
  process.exit(2);
}
// The native driver starts the app from its own working directory: give it an absolute path.
const application = resolve(binary);
const DRIVER = process.env.TAURI_DRIVER_URL ?? "http://127.0.0.1:4444";
const TIMEOUT_MS = 60_000;
// Diagnose while the session is still starting (msedgedriver gives up after 60 s and then closes
// the app, so a dump taken after the failure would miss it).
const SLOW_SESSION_MS = 20_000;
const DIAGNOSTICS = "tauri-driver-diagnostics";
// The W3C key of an element reference.
const ELEMENT = "element-6066-11e4-a52e-4f735466cecf";

const en = JSON.parse(readFileSync(new URL("../../../locales/en/app.json", import.meta.url), "utf8"));
const expected = [en["onboarding.welcome.title"], en["nav.overview"]];
const { identifier } = JSON.parse(readFileSync(new URL("../../src-tauri/tauri.conf.json", import.meta.url), "utf8"));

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

/** Runs a diagnostic command; its output, or why it couldn't run. Never throws. */
function run(command, args) {
  return new Promise((done) => {
    execFile(command, args, { timeout: 30_000, maxBuffer: 8 << 20, windowsHide: true }, (error, stdout, stderr) => {
      const out = `${stdout}${stderr}`.trim();
      done(error && !out ? `(${command} failed: ${error.message})` : out || "(nothing)");
    });
  });
}

const POWERSHELL_PROCESSES = `
Get-CimInstance Win32_Process |
  Where-Object { $_.Name -match '^(kipple|msedgewebview2|msedgedriver|tauri-driver)' } |
  ForEach-Object { "[$($_.ProcessId) <- $($_.ParentProcessId)] $($_.Name): $($_.CommandLine)" }`;
// Where WebView2 may write it: the browser's own --user-data-dir (msedgedriver's scoped_dir, which
// was under C:\Windows\SystemTemp in CI), SystemTemp itself, %TEMP% and %LOCALAPPDATA%.
const POWERSHELL_DEVTOOLS = `
$dirs = @($env:TEMP, $env:LOCALAPPDATA, (Join-Path $env:SystemRoot 'SystemTemp'))
Get-CimInstance Win32_Process -Filter "Name = 'msedgewebview2.exe'" | ForEach-Object {
  if ($_.CommandLine -match '--user-data-dir=(?:"([^"]+)"|(\S+))') {
    if ($Matches[1]) { $dirs += $Matches[1] } else { $dirs += $Matches[2] }
  }
}
$dirs | Where-Object { $_ -and (Test-Path $_) } | Sort-Object -Unique | ForEach-Object {
  "searched: $_"
  Get-ChildItem -Path $_ -Filter DevToolsActivePort -Recurse -Depth 6 -Force -ErrorAction SilentlyContinue |
    ForEach-Object { "  $($_.FullName) ($($_.LastWriteTime)): $((Get-Content $_.FullName -ErrorAction SilentlyContinue) -join ' ')" }
}`;

/** Where Tauri puts `app_log_dir()` for this identifier. */
function appLogDir() {
  if (process.platform === "win32") return join(process.env.LOCALAPPDATA ?? "", identifier, "logs");
  if (process.platform === "darwin") return join(homedir(), "Library", "Logs", identifier);
  return join(process.env.XDG_DATA_HOME || join(homedir(), ".local", "share"), identifier, "logs");
}

function tail(path, lines) {
  try {
    return readFileSync(path, "utf8").trimEnd().split("\n").slice(-lines).join("\n");
  } catch (error) {
    return `(can't read: ${error.message})`;
  }
}

async function diagnose(reason) {
  const section = (title, body) => console.error(`\n--- ${title} ---\n${body}`);
  console.error(`\n=== tauri-driver smoke diagnostics: ${reason} ===`);
  console.error(`application: ${application} (${existsSync(application) ? "exists" : "MISSING"})`);
  if (process.platform === "win32") {
    section("processes", await run("powershell", ["-NoProfile", "-NonInteractive", "-Command", POWERSHELL_PROCESSES]));
    section("DevToolsActivePort files", await run("powershell", ["-NoProfile", "-NonInteractive", "-Command", POWERSHELL_DEVTOOLS]));
  } else {
    const ps = await run("ps", ["-eo", "pid,ppid,args"]);
    section("processes", ps.split("\n").filter((l, i) => i === 0 || /kipple|WebKit|tauri-driver/i.test(l)).join("\n"));
  }
  // Daily files named kipple.YYYY-MM-DD.log: the last one is this run's.
  const logs = appLogDir();
  const newest = existsSync(logs) ? readdirSync(logs).filter((f) => f.endsWith(".log")).sort().at(-1) : undefined;
  section(`app log (${logs})`, newest ? `${newest}, last 80 lines:\n${tail(join(logs, newest), 80)}` : "(no log file)");
  if (newest) {
    mkdirSync(DIAGNOSTICS, { recursive: true });
    copyFileSync(join(logs, newest), join(DIAGNOSTICS, newest));
  }
  const driverLog = process.env.NATIVE_DRIVER_LOG;
  if (driverLog) section(`native driver log (${driverLog}, last 150 lines)`, tail(driverLog, 150));
  console.error("=== end of diagnostics ===\n");
}

/** A new session, with a diagnostics dump if it takes longer than usual. */
async function newSession() {
  const pending = wd("POST", "/session", {
    capabilities: { alwaysMatch: { "tauri:options": { application } }, firstMatch: [{}] },
  });
  let timer;
  const slow = new Promise((done) => {
    timer = setTimeout(() => done("slow"), SLOW_SESSION_MS);
  });
  const first = await Promise.race([pending.then(() => "ready", () => "failed"), slow]);
  clearTimeout(timer);
  if (first === "slow") await diagnose(`no session after ${SLOW_SESSION_MS / 1000} s, still waiting`);
  return pending;
}

let id;
try {
  await waitForDriver();
  id = (await newSession()).sessionId;
  let heading = "";
  const end = Date.now() + TIMEOUT_MS;
  while (!expected.includes(heading)) {
    if (Date.now() > end) throw new Error(`no expected heading after ${TIMEOUT_MS} ms; last seen: ${JSON.stringify(heading)}`);
    await sleep(500);
    const found = await wd("POST", `/session/${id}/elements`, { using: "css selector", value: "h1" }).catch(() => []);
    const texts = await Promise.all(found.map((el) => wd("GET", `/session/${id}/element/${el[ELEMENT]}/text`).catch(() => "")));
    heading = texts.find((t) => expected.includes(t.trim()))?.trim() ?? texts[0] ?? "";
  }
  console.log(`tauri-driver smoke OK: main window shows "${heading}"`);
} catch (error) {
  console.error(`tauri-driver smoke FAILED: ${error.message}`);
  await diagnose("failure");
  process.exitCode = 1;
} finally {
  if (id) {
    const png = await wd("GET", `/session/${id}/screenshot`).catch(() => null);
    if (png) writeFileSync(screenshot, Buffer.from(png, "base64"));
    await wd("DELETE", `/session/${id}`).catch(() => {});
  }
}
