// SPDX-License-Identifier: GPL-3.0-or-later
import { createContext, type ReactNode, useCallback, useContext, useMemo, useState } from "react";

import { applyChange, type BrowseState, INITIAL_STATE } from "./model";

interface BrowseContext {
  state: BrowseState;
  /** Merges a change into the choices. */
  update: (change: Partial<BrowseState>) => void;
}

const Context = createContext<BrowseContext | undefined>(undefined);

/** Holds what the browse screen's controls choose, so the sidebar (Locations) and the top bar
 * (search) can change it too. */
export function BrowseProvider({ children }: { children: ReactNode }) {
  const [state, setState] = useState(INITIAL_STATE);
  const update = useCallback((change: Partial<BrowseState>) => setState((s) => applyChange(s, change)), []);
  const value = useMemo(() => ({ state, update }), [state, update]);
  return <Context.Provider value={value}>{children}</Context.Provider>;
}

export function useBrowseState(): BrowseContext {
  const value = useContext(Context);
  if (!value) throw new Error("useBrowseState needs a BrowseProvider");
  return value;
}
