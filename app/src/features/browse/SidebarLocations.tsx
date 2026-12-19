// SPDX-License-Identifier: GPL-3.0-or-later
import { useIntl } from "react-intl";

import { useBrowseState } from "./BrowseProvider";
import { locationName } from "./format";
import { useLocations } from "./useLocations";

/** The Locations under the sections (DESIGN.md §7), each with a dot: green when its volume is
 * connected, grey when it's offline. A click shows only that Location in Browse. */
export function SidebarLocations({ onBrowse }: { onBrowse: () => void }) {
  const intl = useIntl();
  const { state, update } = useBrowseState();
  const { data: locations } = useLocations();
  if (!locations || locations.length === 0) return null;
  const choose = (location: number | undefined) => {
    update({ location });
    onBrowse();
  };
  const row = (active: boolean) =>
    `flex min-h-[30px] w-full items-center gap-2.5 rounded-md border px-2.5 text-start ${
      active ? "border-border bg-surface text-text shadow-1" : "border-transparent text-muted hover:bg-surface-2 hover:text-text"
    }`;
  return (
    <section aria-label={intl.formatMessage({ id: "sidebar.locations" })} className="mt-3 grid min-h-0 gap-0.5 overflow-y-auto">
      <h2 className="px-2.5 pb-1 text-xs font-semibold tracking-wide text-faint uppercase">
        {intl.formatMessage({ id: "sidebar.locations" })}
      </h2>
      <button type="button" aria-pressed={state.location === undefined} onClick={() => choose(undefined)} className={row(state.location === undefined)}>
        {intl.formatMessage({ id: "sidebar.allLocations" })}
      </button>
      {locations.map((location) => {
        const name = locationName(location);
        const status = intl.formatMessage({ id: location.online ? "locations.online" : "locations.offline" });
        return (
          <button
            key={location.id}
            type="button"
            aria-pressed={state.location === location.id}
            title={location.path}
            onClick={() => choose(location.id)}
            className={row(state.location === location.id)}
          >
            <span
              role="img"
              aria-label={status}
              title={status}
              className={`size-2 shrink-0 rounded-full ${location.online ? "bg-sage" : "bg-faint"}`}
            />
            <span className="truncate">{name}</span>
          </button>
        );
      })}
    </section>
  );
}
