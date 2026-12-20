// SPDX-License-Identifier: GPL-3.0-or-later
import "@testing-library/jest-dom/vitest";

import { cleanup, configure } from "@testing-library/react";
import { afterEach } from "vitest";

// Testing Library only auto-unmounts when Vitest globals are enabled; they are not here.
afterEach(() => cleanup());

// The default 1 s for findBy… flakes when the whole suite runs in parallel on a busy machine.
configure({ asyncUtilTimeout: 4000 });

// jsdom has no layout: every element is 0 × 0, so a virtualised list would render no rows.
// Give elements a size, like a 900 × 600 window.
for (const [property, value] of [
  ["offsetWidth", 900],
  ["offsetHeight", 600],
  ["clientWidth", 900],
  ["clientHeight", 600],
] as const) {
  Object.defineProperty(HTMLElement.prototype, property, { configurable: true, get: () => value });
}
HTMLElement.prototype.getBoundingClientRect = () => new DOMRect(0, 0, 900, 600);
