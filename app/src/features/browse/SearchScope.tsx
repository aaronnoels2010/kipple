// SPDX-License-Identifier: GPL-3.0-or-later
import { useIntl } from "react-intl";

import type { LocationView } from "../../bindings";
import { useBrowseState } from "./BrowseProvider";
import { locationName } from "./format";
import { isSearching } from "./model";

/** Where a search looks, when a Location is chosen in the sidebar: everywhere, or only there. */
export function SearchScope({ locations }: { locations: LocationView[] }) {
  const intl = useIntl();
  const { state, update } = useBrowseState();
  const location = locations.find((l) => l.id === state.location);
  if (!location || !isSearching(state)) return null;
  const option = (here: boolean, label: string) => (
    <button
      type="button"
      aria-pressed={state.searchHere === here}
      onClick={() => update({ searchHere: here })}
      className={`h-[30px] rounded-md border px-2.5 ${
        state.searchHere === here ? "border-border-strong bg-surface-2 text-text" : "border-border text-muted hover:text-text"
      }`}
    >
      {label}
    </button>
  );
  const label = intl.formatMessage({ id: "browse.scope" });
  return (
    <div role="group" aria-label={label} className="flex flex-wrap items-center gap-2">
      <span aria-hidden="true" className="text-muted">
        {label}
      </span>
      {option(false, intl.formatMessage({ id: "sidebar.allLocations" }))}
      {option(true, intl.formatMessage({ id: "browse.scope.here" }, { name: locationName(location) }))}
    </div>
  );
}
