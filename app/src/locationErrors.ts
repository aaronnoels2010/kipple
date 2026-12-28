// SPDX-License-Identifier: GPL-3.0-or-later

/** Backend error codes (ADR-0004) → messages. */
const LOCATION_ERRORS: Record<string, string> = {
  location_not_a_folder: "locations.error.notAFolder",
  location_default_missing: "locations.error.defaultMissing",
  location_unsupported_name: "locations.error.unsupportedName",
  location_protected: "locations.error.protected",
  location_already_added: "locations.error.alreadyAdded",
  location_inside_location: "locations.error.insideLocation",
  location_contains_location: "locations.error.containsLocation",
  location_unreadable: "locations.error.unreadable",
  location_storage_failed: "locations.error.storageFailed",
  location_not_found: "locations.error.notFound",
  location_dialog_failed: "locations.error.dialogFailed",
};

export const locationErrorKey = (code: string) => LOCATION_ERRORS[code] ?? "locations.error.unknown";
