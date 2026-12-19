// SPDX-License-Identifier: GPL-3.0-or-later
import type { IntlShape } from "react-intl";

import type { LocationView } from "../../bindings";

export function formatDate(intl: IntlShape, ms: number | null): string {
  return ms === null ? "" : intl.formatDate(ms, { dateStyle: "medium" });
}

/** The folder's own name, for display: "/Volumes/USB/Photos" becomes "Photos". */
export function locationName(location: LocationView): string {
  return location.path.split(/[\\/]/).filter(Boolean).pop() ?? location.path;
}
