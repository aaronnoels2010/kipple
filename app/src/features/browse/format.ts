// SPDX-License-Identifier: GPL-3.0-or-later
import type { IntlShape } from "react-intl";

import type { LocationView } from "../../bindings";

const UNITS = ["byte", "kilobyte", "megabyte", "gigabyte", "terabyte"] as const;

/** A size in the language's number format, in decimal units (1 MB = 1,000,000 bytes). */
export function formatSize(intl: IntlShape, bytes: number): string {
  let value = bytes;
  let unit = 0;
  while (value >= 1000 && unit < UNITS.length - 1) {
    value /= 1000;
    unit++;
  }
  return intl.formatNumber(value, {
    style: "unit",
    unit: UNITS[unit],
    unitDisplay: "short",
    maximumFractionDigits: unit === 0 || value >= 100 ? 0 : 1,
  });
}

export function formatDate(intl: IntlShape, ms: number | null): string {
  return ms === null ? "" : intl.formatDate(ms, { dateStyle: "medium" });
}

/** The folder's own name, for display: "/Volumes/USB/Photos" becomes "Photos". */
export function locationName(location: LocationView): string {
  return location.path.split(/[\\/]/).filter(Boolean).pop() ?? location.path;
}
