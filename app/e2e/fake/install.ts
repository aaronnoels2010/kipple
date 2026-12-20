// SPDX-License-Identifier: GPL-3.0-or-later
// Installs the e2e fake of the Tauri IPC before the app starts. Only the `e2e` Vite mode loads
// this file (vite.config.ts); `e2e/check-bundle.mjs` proves the production bundle doesn't have it.
import { mockIPC, mockWindows } from "@tauri-apps/api/mocks";

import { camel, type CommandName, makeHandlers } from "./handlers";
import { SCENARIOS } from "./scenarios";
import { FAKE_MARKER, World } from "./world";
import type { FakeHandle } from "./global";

const config = window.__KIPPLE_E2E__ ?? {};
const world = new World();
if (config.os) world.os = config.os;
world.holdScans = config.holdScans ?? false;
SCENARIOS[config.scenario ?? "home"](world);
const handlers = makeHandlers(world);
const fake: FakeHandle = { marker: FAKE_MARKER, world, calls: [], unhandled: [] };
window.__kippleFake = fake;

mockWindows("main");
mockIPC(
  (cmd, args) => {
    fake.calls.push({ cmd, args: args ?? {} });
    // Window and app plugins (theme, autostart…): nothing to model.
    if (cmd.startsWith("plugin:")) return null;
    const handler = handlers[camel(cmd) as CommandName] as ((...a: unknown[]) => unknown) | undefined;
    if (!handler) {
      fake.unhandled.push(cmd);
      throw new Error(`e2e fake: no command ${cmd}`);
    }
    // The bindings build `args` from the parameters in their order (see bindings.test.ts).
    return handler(...Object.values((args ?? {}) as Record<string, unknown>));
  },
  { shouldMockEvents: true },
);
