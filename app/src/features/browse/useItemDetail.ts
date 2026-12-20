// SPDX-License-Identifier: GPL-3.0-or-later
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useCallback } from "react";

import { commands, type ItemDetailView } from "../../bindings";
import type { PreviewMeta } from "../../preview/PreviewPane";
import { BackendError } from "./useItems";

const detailKey = (id: number) => ["item", id] as const;

/** Everything known about one Item (`items_get`), for the metadata panel. */
export function useItemDetail(id: number) {
  return useQuery({
    queryKey: detailKey(id),
    queryFn: async (): Promise<ItemDetailView> => {
      const result = await commands.itemsGet(id);
      if (result.status === "error") throw new BackendError(result.error.code);
      return result.data;
    },
  });
}

/** What a renderer learned (pages, duration) goes into the index, next to the other metadata,
 * proved by the preview URL it came from, and the panel shows it from there. A failure to cache is only a missed cache: nothing to say. */
export function useCacheMeta(id: number) {
  const client = useQueryClient();
  return useCallback(
    (meta: PreviewMeta, url: string) => {
      void commands
        .itemsCacheMeta(url, meta.pages ?? null, meta.durationSeconds ?? null)
        .then((result) => {
          if (result.status === "ok") void client.invalidateQueries({ queryKey: detailKey(id) });
        })
        .catch(() => {});
    },
    [id, client],
  );
}
