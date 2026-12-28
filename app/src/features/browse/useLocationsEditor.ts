// SPDX-License-Identifier: GPL-3.0-or-later
import { useQueryClient } from "@tanstack/react-query";
import { useCallback, useState } from "react";

import type { Coded } from "../../bindings";
import { LOCATIONS_KEY, useLocations } from "./useLocations";

type Result = { status: "ok" } | { status: "error"; error: Coded };
const UNKNOWN: Coded = { code: "unknown", params: {} };

/** The Locations, and changes to them: one at a time, with the error of the last one. */
export function useLocationsEditor() {
  const client = useQueryClient();
  const { data: locations, error: loadError, refetch } = useLocations();
  const [changeError, setChangeError] = useState<Coded>();
  const [busy, setBusy] = useState(false);
  // A list that couldn't be loaded is an error of its own: the backend's code is the message.
  const error = changeError ?? (loadError ? { code: loadError.message, params: {} } : undefined);
  /** Runs one change (one at a time), shows its error if any, and reloads the list. */
  const run = useCallback(
    async (change: () => Promise<Result>) => {
      setBusy(true);
      setChangeError(undefined);
      const result = await change().catch((): Result => ({ status: "error", error: UNKNOWN }));
      if (result.status === "error") setChangeError(result.error);
      await client.invalidateQueries({ queryKey: LOCATIONS_KEY });
      setBusy(false);
    },
    [client],
  );
  const retry = () => {
    setChangeError(undefined);
    return refetch();
  };
  return { locations, error, busy, run, retry };
}
