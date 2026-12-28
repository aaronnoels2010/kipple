// SPDX-License-Identifier: GPL-3.0-or-later

/** Locale key for each failure code a plans command can send; anything else gets the generic one. */
const ERRORS: Record<string, string> = {
  plan_not_found: "plan.error.planNotFound",
  plan_expired: "plan.error.planExpired",
  plan_not_open: "plan.error.planNotOpen",
  plan_empty: "plan.error.planEmpty",
  plan_corrupt: "plan.error.planCorrupt",
  resolution_invalid: "plan.error.resolutionInvalid",
  plan_needs_confirmation: "plan.error.planNeedsConfirmation",
  plan_policy_exceeded: "plan.error.planPolicyExceeded",
  state_failed: "plan.error.stateFailed",
  state_unavailable: "plan.error.stateUnavailable",
  plan_task_failed: "plan.error.taskFailed",
  too_many_items: "plan.error.tooManyItems",
  sync_roots_unavailable: "plan.error.syncRootsUnavailable",
  cache_not_found: "plan.error.cacheNotFound",
  cache_programs_unknown: "plan.error.cacheProgramsUnknown",
  cache_in_use: "plan.error.cacheInUse",
  // Items left out of a plan (`skipped`).
  item_not_found: "plan.error.itemNotFound",
  item_offline: "plan.error.itemOffline",
  item_outside_location: "plan.error.itemOutsideLocation",
  item_missing: "plan.error.itemMissing",
  already_there: "plan.error.alreadyThere",
  move_into_itself: "plan.error.moveIntoItself",
  move_cross_volume: "plan.error.moveCrossVolume",
  destination_unknown: "plan.error.destinationUnknown",
  destination_not_folder: "plan.error.destinationNotFolder",
  destination_protected: "plan.error.destinationProtected",
  destination_dialog_failed: "plan.error.destinationDialogFailed",
};

export const planErrorKey = (code: string) => ERRORS[code] ?? "plan.error.unknown";

/** Locale key for each Validator issue code (`IssueView.code`), worded for a count of files. */
const ISSUES: Record<string, string> = {
  conflict: "plan.issue.conflict",
  protected: "plan.issue.protected",
  invalid_name: "plan.issue.invalidName",
  locked: "plan.issue.locked",
  placeholder: "plan.issue.placeholder",
  outside_locations: "plan.issue.outsideLocations",
  no_trash_on_volume: "plan.issue.noTrashOnVolume",
  cross_volume_not_supported: "plan.issue.crossVolumeNotSupported",
  sync_root_notice: "plan.issue.syncRootNotice",
};

export const planIssueKey = (code: string) => ISSUES[code] ?? "plan.issue.unknown";
