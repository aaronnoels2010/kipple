// SPDX-License-Identifier: GPL-3.0-or-later
import { describe, expect, it } from "vitest";

import { planErrorKey } from "./planErrors";

describe("planErrorKey", () => {
  it("maps a known code to its message and anything else to the generic one", () => {
    expect(planErrorKey("plan_expired")).toBe("plan.error.planExpired");
    expect(planErrorKey("never_heard_of_it")).toBe("plan.error.unknown");
  });
});
