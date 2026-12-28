// SPDX-License-Identifier: GPL-3.0-or-later
import { Plus } from "lucide-react";
import { type DragEvent, useState } from "react";
import { FormattedMessage, useIntl } from "react-intl";

import { commands } from "../../bindings";
import { IconButton } from "../../components/IconButton";
import { locationErrorKey } from "../../locationErrors";
import { carriesItems } from "../move/drag";
import { useMove } from "../move/MoveProvider";

import { useBrowseState } from "./BrowseProvider";
import { locationName } from "./format";
import { shownLocation } from "./model";
import { useLocationsEditor } from "./useLocationsEditor";

/** The Locations under the sections (DESIGN.md §7), each with a dot: green when its volume is
 * connected, grey when it's offline. A click shows only that Location in Browse. */
export function SidebarLocations({ onBrowse }: { onBrowse: () => void }) {
  const intl = useIntl();
  const { state, update } = useBrowseState();
  const { locations, error, busy, run } = useLocationsEditor();
  const move = useMove();
  const [over, setOver] = useState<number>();
  if (!locations) return null;
  const shown = shownLocation(state);
  const choose = (location: number | undefined) => {
    // During a search a click narrows it to that Location.
    update({ location, searchHere: location !== undefined });
    onBrowse();
  };
  const row = (active: boolean) =>
    `flex min-h-[30px] w-full items-center gap-2.5 rounded-md border px-2.5 text-start ${
      active ? "border-border bg-surface text-text shadow-1" : "border-transparent text-muted hover:bg-surface-2 hover:text-text"
    }`;
  /** Items dragged from Browse onto a Location move into its root folder (K-7.1). */
  const dropOn = (id: number, name: string) => {
    const takes = (e: DragEvent) => {
      if (!carriesItems(e.dataTransfer)) return false;
      e.preventDefault();
      e.dataTransfer.dropEffect = "move";
      return true;
    };
    return {
      onDragEnter: (e: DragEvent) => takes(e) && setOver(id),
      onDragOver: takes,
      onDragLeave: (e: DragEvent) => {
        if (!e.currentTarget.contains(e.relatedTarget as Node | null)) setOver((current) => (current === id ? undefined : current));
      },
      onDrop: (e: DragEvent) => {
        setOver(undefined);
        move?.drop(e, { destination: { kind: "location", id }, name });
      },
    };
  };
  return (
    <section aria-label={intl.formatMessage({ id: "sidebar.locations" })} className="mt-3 grid min-h-0 gap-0.5 overflow-y-auto">
      <div className="flex items-center justify-between ps-2.5">
        <h2 className="text-xs font-semibold tracking-wide text-faint uppercase">
          <FormattedMessage id="sidebar.locations" />
        </h2>
        <IconButton label={intl.formatMessage({ id: "locations.add" })} icon={Plus} disabled={busy} onClick={() => void run(() => commands.locationsAddViaDialog())} />
      </div>
      {error && (
        <p role="alert" className="rounded-md bg-comb-soft px-2.5 py-1.5 text-[12.5px] text-comb">
          <FormattedMessage id={locationErrorKey(error.code)} />
        </p>
      )}
      {locations.length > 0 && (
        <button type="button" aria-pressed={shown === undefined} onClick={() => choose(undefined)} className={row(shown === undefined)}>
          <FormattedMessage id="sidebar.allLocations" />
        </button>
      )}
      {locations.map((location) => {
        const name = locationName(location);
        const status = intl.formatMessage({ id: location.online ? "locations.online" : "locations.offline" });
        return (
          <button
            key={location.id}
            type="button"
            aria-pressed={shown === location.id}
            title={location.path}
            onClick={() => choose(location.id)}
            {...(move && location.enabled && location.online && dropOn(location.id, name))}
            className={`${row(shown === location.id)} ${over === location.id ? "outline-2 -outline-offset-2 outline-yolk outline-dashed" : ""}`}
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
