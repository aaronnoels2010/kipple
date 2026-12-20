// SPDX-License-Identifier: GPL-3.0-or-later
import { describe, expect, it } from "vitest";

import { planErrorKey, planIssueKey } from "./planErrors";

describe("planIssueKey", () => {
  it("maps a Validator issue code to its message and anything else to the generic one", () => {
    expect(planIssueKey("cross_volume_not_supported")).toBe("plan.issue.crossVolumeNotSupported");
    expect(planIssueKey("never_heard_of_it")).toBe("plan.issue.unknown");
  });
});

describe("planErrorKey", () => {
  it("maps a known code to its message and anything else to the generic one", () => {
    expect(planErrorKey("plan_expired")).toBe("plan.error.planExpired");
    expect(planErrorKey("never_heard_of_it")).toBe("plan.error.unknown");
  });
});
