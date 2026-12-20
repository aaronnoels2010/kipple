// SPDX-License-Identifier: GPL-3.0-or-later
import { describe, expect, it } from "vitest";

import { errorKey, issueKey, presetErrorKey } from "./messages";

describe("rename messages", () => {
  it("words rename failures itself and leaves every other plan code to the plan store", () => {
    expect(errorKey("rename_steps_invalid")).toBe("rename.error.renameStepsInvalid");
    expect(errorKey("rename_failed")).toBe("rename.error.unknown");
    for (const [code, key] of [
      ["plan_policy_exceeded", "plan.error.planPolicyExceeded"],
      ["plan_not_open", "plan.error.planNotOpen"],
      ["state_failed", "plan.error.stateFailed"],
      ["too_many_items", "plan.error.tooManyItems"],
      ["sync_roots_unavailable", "plan.error.syncRootsUnavailable"],
      ["plan_task_failed", "plan.error.taskFailed"],
    ]) {
      expect(errorKey(code!)).toBe(key);
    }
  });

  it("knows every preset failure", () => {
    for (const code of ["rename_presets_failed", "rename_preset_not_found", "rename_preset_builtin"]) {
      expect(presetErrorKey(code)).not.toBe("rename.preset.error.unknown");
    }
  });

  it("says why a row's Item can't be renamed now", () => {
    expect(issueKey("item_offline")).toBe("plan.error.itemOffline");
    expect(issueKey("item_missing")).toBe("plan.error.itemMissing");
    expect(issueKey("item_not_found")).toBe("plan.error.itemNotFound");
    expect(issueKey("item_outside_location")).toBe("plan.error.itemOutsideLocation");
  });
});
