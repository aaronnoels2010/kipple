// SPDX-License-Identifier: GPL-3.0-or-later
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useEffect } from "react";

import { type BigFileView, commands, events, type StorageAtInput, type StorageDiskView, type StorageLevelView } from "../../bindings";
import { unlistenLater } from "../../events";
import { BackendError } from "../browse/useItems";

/** A scan reports many times a second, and each level adds up everything inside it. */
const REFETCH_EVERY_MS = 2000;

/** One level of the storage map. Not `live`: what was read before, without asking again. */
export function useStorageLevel(at: StorageAtInput, live = true) {
  return useQuery({
    queryKey: ["storage", "level", at],
    enabled: live,
    queryFn: async (): Promise<StorageLevelView> => {
      const result = await commands.storageLevel(at);
      if (result.status === "error") throw new BackendError(result.error.code);
      return result.data;
    },
  });
}

/** The biggest files anywhere in a level. */
export function useBiggestFiles(at: StorageAtInput) {
  return useQuery({
    queryKey: ["storage", "biggest", at],
    queryFn: async (): Promise<BigFileView[]> => {
      const result = await commands.storageBiggest(at);
      if (result.status === "error") throw new BackendError(result.error.code);
      return result.data;
    },
  });
}

export function useStorageDisks() {
  return useQuery({
    queryKey: ["storage", "disks"],
    queryFn: async (): Promise<StorageDiskView[]> => {
      const result = await commands.storageDisks();
      if (result.status === "error") throw new BackendError(result.error.code);
      return result.data;
    },
  });
}

/** Refetches the map when a scan changed the index, or a drive came or went. One at a time: a
 * cancelled request would still run to its end in the backend. */
export function useStorageRefresh() {
  const client = useQueryClient();
  useEffect(() => {
    let timer: ReturnType<typeof setTimeout> | undefined;
    const refresh = () => {
      timer ??= setTimeout(() => {
        timer = undefined;
        if (client.isFetching({ queryKey: ["storage"] })) return refresh();
        void client.invalidateQueries({ queryKey: ["storage"] });
      }, REFETCH_EVERY_MS);
    };
    const stops = [events.indexChanged.listen(refresh), events.locationOnlineChanged.listen(refresh)];
    // Back from the Trash or another app: the free space can have changed.
    const back = () => void client.invalidateQueries({ queryKey: ["storage", "disks"] });
    window.addEventListener("focus", back);
    return () => {
      window.removeEventListener("focus", back);
      clearTimeout(timer);
      stops.forEach(unlistenLater);
    };
  }, [client]);
}
