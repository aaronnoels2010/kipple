// SPDX-License-Identifier: GPL-3.0-or-later
import { ArrowLeft, ChevronRight } from "lucide-react";
import { useIntl } from "react-intl";

import type { LocationView } from "../../bindings";
import { hasModifier } from "../../shell/platform";
import { useBrowseState } from "./BrowseProvider";
import { locationName } from "./format";
import { shownFolder } from "./model";

/** Whether a key press asks for the folder above: ⌘↑ as in Finder, Alt ↑ as in Explorer. */
export const isFolderUp = (e: KeyboardEvent): boolean => e.key === "ArrowUp" && !e.shiftKey && (e.altKey || hasModifier(e));

/** The folders opened to get to the one Browse shows, each a way back. */
export function FolderPath({ locations, onGo }: { locations: LocationView[]; onGo: (depth: number) => void }) {
  const intl = useIntl();
  const { state } = useBrowseState();
  if (!shownFolder(state)) return null;
  const location = locations.find((l) => l.id === state.location);
  const names = [location ? locationName(location) : intl.formatMessage({ id: "sidebar.allLocations" }), ...state.folders.map((f) => f.name)];
  const depth = state.folders.length;
  return (
    <nav aria-label={intl.formatMessage({ id: "browse.path" })} className="flex min-w-0 items-center gap-2">
      <button
        type="button"
        aria-label={intl.formatMessage({ id: "browse.path.back" })}
        title={intl.formatMessage({ id: "browse.path.back" })}
        onClick={() => onGo(depth - 1)}
        className="grid size-[30px] shrink-0 place-content-center rounded-md border border-border bg-surface shadow-1 hover:bg-surface-2"
      >
        <ArrowLeft size={16} strokeWidth={1.9} aria-hidden="true" />
      </button>
      <ol className="flex min-w-0 flex-wrap items-center gap-1">
        {names.map((name, i) => (
          <li key={i} className="flex min-w-0 items-center gap-1">
            {i > 0 && <ChevronRight size={14} aria-hidden="true" className="shrink-0 text-muted" />}
            {i === depth ? (
              <span aria-current="location" className="max-w-[240px] truncate px-1 py-0.5 font-semibold">
                {name}
              </span>
            ) : (
              <button type="button" onClick={() => onGo(i)} className="min-h-6 max-w-[240px] truncate rounded-sm px-1 py-0.5 text-muted hover:text-text">
                {name}
              </button>
            )}
          </li>
        ))}
      </ol>
    </nav>
  );
}
