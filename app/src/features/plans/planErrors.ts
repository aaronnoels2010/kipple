// SPDX-License-Identifier: GPL-3.0-or-later

/** Locale key for each failure code a plans command can send; anything else gets the generic one. */
const ERRORS: Record<string, string> = {
  plan_not_found: "plan.error.planNotFound",
  plan_expired: "plan.error.planExpired",
  plan_not_open: "plan.error.planNotOpen",
  plan_empty: "plan.error.planEmpty",
  plan_corrupt: "plan.error.planCorrupt",
  resolution_unsupported: "plan.error.resolutionUnsupported",
  resolution_invalid: "plan.error.resolutionInvalid",
  plan_needs_confirmation: "plan.error.planNeedsConfirmation",
  plan_policy_exceeded: "plan.error.planPolicyExceeded",
  state_failed: "plan.error.stateFailed",
  state_unavailable: "plan.error.stateUnavailable",
  plan_task_failed: "plan.error.taskFailed",
  too_many_items: "plan.error.tooManyItems",
  sync_roots_unavailable: "plan.error.syncRootsUnavailable",
  // Items left out of a plan (`skipped`).
  item_not_found: "plan.error.itemNotFound",
  item_offline: "plan.error.itemOffline",
  item_outside_location: "plan.error.itemOutsideLocation",
  item_missing: "plan.error.itemMissing",
};

export const planErrorKey = (code: string) => ERRORS[code] ?? "plan.error.unknown";
