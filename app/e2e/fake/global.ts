// SPDX-License-Identifier: GPL-3.0-or-later
import type { ScenarioName } from "./scenarios";
import type { World } from "./world";

/** What a test sets before the page loads (`openApp`). */
export interface FakeConfig {
  scenario?: ScenarioName;
  os?: "macos" | "windows" | "linux";
  /** Scans wait at "running" until `__kippleFake.world.releaseScans()`. */
  holdScans?: boolean;
}

/** What the page exposes to the test: the world to inspect, and every IPC call. */
export interface FakeHandle {
  marker: string;
  world: World;
  calls: { cmd: string; args: unknown }[];
  /** Commands the fake has no handler for (should stay empty). */
  unhandled: string[];
}

declare global {
  interface Window {
    __KIPPLE_E2E__?: FakeConfig;
    __kippleFake?: FakeHandle;
  }
}
