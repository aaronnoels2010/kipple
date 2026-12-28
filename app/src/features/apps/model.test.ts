// SPDX-License-Identifier: GPL-3.0-or-later
import { describe, expect, it } from "vitest";

import type { AppView } from "../../bindings";
import { isUnused, sortApps, total, withSizes } from "./model";

const app = (id: string, extra: Partial<AppView> = {}): AppView => ({
  id,
  name: id,
  version: null,
  bytes: null,
  measurable: true,
  last_used: null,
  can_reveal: true,
  ...extra,
});
const NOW = Date.UTC(2026, 11, 28);

describe("apps", () => {
  it("fills in measured sizes, and keeps what the system said", () => {
    const apps = withSizes([app("a"), app("b", { bytes: 5 }), app("c")], [
      { id: "a", bytes: 10 },
      { id: "b", bytes: 99 },
    ]);
    expect(apps.map((a) => a.bytes)).toEqual([10, 5, null]);
    expect(total(apps)).toEqual({ count: 2, bytes: 15 });
  });

  it("calls an app unused only when a record says so", () => {
    expect(isUnused(app("a", { last_used: Date.UTC(2026, 1, 1) }), NOW)).toBe(true);
    expect(isUnused(app("a", { last_used: Date.UTC(2026, 10, 1) }), NOW)).toBe(false);
    expect(isUnused(app("a"), NOW)).toBe(false);
  });

  it("sorts, with the unknown last", () => {
    const apps = [app("c", { bytes: 1, last_used: 9 }), app("b"), app("a", { bytes: 7, last_used: 3 }), app("d")];
    const ids = (sort: Parameters<typeof sortApps>[1]) => sortApps(apps, sort).map((a) => a.id).join("");
    expect(ids("size")).toBe("acbd");
    expect(ids("lastUsed")).toBe("acbd");
    expect(ids("name")).toBe("abcd");
  });
});
