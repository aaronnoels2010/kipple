// SPDX-License-Identifier: GPL-3.0-or-later
import { planErrorKey } from "../plans/planErrors";

// Locale keys by code. Written out, not built from the code, so the catalog test can see which keys
// the UI uses (and a code this build doesn't know falls back to a generic message).

export const STEP_LABEL: Record<string, string> = {
  replace: "rename.step.replace",
  remove: "rename.step.remove",
  prefix: "rename.step.prefix",
  suffix: "rename.step.suffix",
  sequence: "rename.step.sequence",
  case: "rename.step.case",
  date: "rename.step.date",
  trim: "rename.step.trim",
  normalise: "rename.step.normalise",
  extension: "rename.step.extension",
  set: "rename.step.set",
};

export const SCOPE_LABEL = {
  stem: "rename.scope.stem",
  extension: "rename.scope.extension",
  name: "rename.scope.name",
} as const;

export const POSITION_LABEL = { start: "rename.position.start", end: "rename.position.end" } as const;

export const CASE_LABEL = {
  lower: "rename.case.lower",
  upper: "rename.case.upper",
  title: "rename.case.title",
  kebab: "rename.case.kebab",
  snake: "rename.case.snake",
} as const;

export const SOURCE_LABEL = {
  created: "rename.source.created",
  modified: "rename.source.modified",
  exif_date: "rename.source.exifDate",
} as const;

export const NORMALISE_LABEL = {
  nfc: "rename.normalise.nfc",
  strip_accents: "rename.normalise.stripAccents",
} as const;

/** What stops a row: a name problem or a conflict. */
export const ISSUE: Record<string, string> = {
  empty: "rename.issue.empty",
  dot_name: "rename.issue.dotName",
  illegal_char: "rename.issue.illegalChar",
  reserved_name: "rename.issue.reservedName",
  trailing_dot: "rename.issue.trailingDot",
  trailing_space: "rename.issue.trailingSpace",
  too_long: "rename.issue.tooLong",
  path_too_long: "rename.issue.pathTooLong",
  not_unicode: "rename.issue.notUnicode",
  not_normalised: "rename.issue.notNormalised",
  duplicate_in_batch: "rename.issue.duplicateInBatch",
  exists_in_folder: "rename.issue.existsInFolder",
  missing_date: "rename.issue.missingDate",
  rename_cycle: "rename.issue.renameCycle",
  // An Item that can't be acted on now: skipped by the preview, left out of the plan.
  item_not_found: "plan.error.itemNotFound",
  item_offline: "plan.error.itemOffline",
  item_outside_location: "plan.error.itemOutsideLocation",
  item_missing: "plan.error.itemMissing",
};
export const issueKey = (code: string) => ISSUE[code] ?? "rename.issue.unknown";

export const STEP_ERROR: Record<string, string> = {
  empty_find: "rename.stepError.emptyFind",
  bad_regex: "rename.stepError.badRegex",
  bad_date_format: "rename.stepError.badDateFormat",
  bad_extension: "rename.stepError.badExtension",
  step_too_large: "rename.stepError.stepTooLarge",
};
export const stepErrorKey = (code: string) => STEP_ERROR[code] ?? "rename.stepError.unknown";

/** The rename commands' own failures, and plan codes a rename words its own way; every other code
 * is the plan store's (`planErrorKey`). */
const ERROR: Record<string, string> = {
  rename_failed: "rename.error.unknown",
  unknown: "rename.error.unknown",
  rename_folder_unreadable: "rename.error.renameFolderUnreadable",
  rename_too_many_items: "rename.error.renameTooManyItems",
  rename_steps_invalid: "rename.error.renameStepsInvalid",
  rename_preview_stale: "rename.error.previewStale",
  plan_empty: "rename.error.planEmpty",
  plan_expired: "rename.error.planExpired",
};
export const errorKey = (code: string) => ERROR[code] ?? planErrorKey(code);

const PRESET_ERROR: Record<string, string> = {
  rename_preset_bad_name: "rename.preset.error.renamePresetBadName",
  rename_preset_name_reserved: "rename.preset.error.renamePresetNameReserved",
  rename_preset_bad_steps: "rename.preset.error.renamePresetBadSteps",
  rename_presets_full: "rename.preset.error.renamePresetsFull",
  rename_presets_failed: "rename.preset.error.renamePresetsFailed",
  rename_preset_not_found: "rename.preset.error.renamePresetNotFound",
  rename_preset_builtin: "rename.preset.error.renamePresetBuiltin",
};
export const presetErrorKey = (code: string) => PRESET_ERROR[code] ?? "rename.preset.error.unknown";

/** Built-in presets are named by locale strings, not by the backend. */
const PRESET_NAME: Record<string, string> = { holiday_photos: "rename.preset.holidayPhotos" };
export const presetNameKey = (id: string) => PRESET_NAME[id];
