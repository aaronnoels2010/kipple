// SPDX-License-Identifier: GPL-3.0-or-later
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useEffect } from "react";

import { commands, events, type LocationView } from "../../bindings";
import { unlistenLater } from "../../events";

export const LOCATIONS_KEY = ["locations"] as const;

/** The Locations with their online state: refreshed when the backend sees a volume come or go,
 * and when the window gets focus again (a drive plugged in meanwhile). */
export function useLocations() {
  const client = useQueryClient();
  useEffect(() => {
    const refresh = () => void client.invalidateQueries({ queryKey: LOCATIONS_KEY });
    window.addEventListener("focus", refresh);
    const stop = events.locationOnlineChanged.listen(refresh);
    return () => {
      window.removeEventListener("focus", refresh);
      unlistenLater(stop);
    };
  }, [client]);
  return useQuery({
    queryKey: LOCATIONS_KEY,
    queryFn: async (): Promise<LocationView[]> => {
      const result = await commands.locationsList();
      if (result.status === "error") throw new Error(result.error.code);
      return result.data;
    },
  });
}
