// SPDX-License-Identifier: GPL-3.0-or-later
// Locale keys for the codes the Executor and Undo send (ADR-0004). A code this
// build doesn't know gets the generic message of its family, never the raw code.

/** `kipple_core::journal::ErrorCode`: why an operation was skipped or failed. */
const APPLY_ERRORS: Record<string, string> = {
  locked_by_process: "apply.error.lockedByProcess",
  permission_denied: "apply.error.permissionDenied",
  controlled_folder_access: "apply.error.controlledFolderAccess",
  not_found: "apply.error.notFound",
  disk_full: "apply.error.diskFull",
  name_invalid: "apply.error.nameInvalid",
  no_trash_on_volume: "apply.error.noTrashOnVolume",
  cross_device_not_supported: "apply.error.crossDeviceNotSupported",
  identity_mismatch: "apply.error.identityMismatch",
  content_changed: "apply.error.contentChanged",
  conflict: "apply.error.conflict",
  not_empty: "apply.error.notEmpty",
  protected: "apply.error.protected",
  trash_location_unknown: "apply.error.trashLocationUnknown",
  previous_step_failed: "apply.error.previousStepFailed",
  interrupted: "apply.error.interrupted",
  outcome_unknown: "apply.error.outcomeUnknown",
  io: "apply.error.io",
};

/** `UndoSkipReason`: why Undo left an operation alone. */
const UNDO_SKIPS: Record<string, string> = {
  identity_mismatch: "undo.skip.identityMismatch",
  not_found: "undo.skip.notFound",
  permanently_deleted: "undo.skip.permanentlyDeleted",
  trash_location_unknown: "undo.skip.trashLocationUnknown",
};

export const applyErrorKey = (code: string) => APPLY_ERRORS[code] ?? "apply.error.unknown";
export const undoSkipKey = (code: string) => UNDO_SKIPS[code] ?? "undo.skip.unknown";
