// SPDX-License-Identifier: GPL-3.0-or-later
import { type InfiniteData, useInfiniteQuery, useQueryClient } from "@tanstack/react-query";
import { useEffect, useState } from "react";

import { commands, events, type ItemsPage } from "../../bindings";
import { unlistenLater } from "../../events";
import { type BrowseState, buildFilter, listKey } from "./model";

/** Rows per request: a screen holds ~30, so a page is several screens of scrolling. */
export const PAGE_SIZE = 300;
/** A scan reports ten times a second; the lists refetch at most this often. */
const REFETCH_EVERY_MS = 1500;

export class BackendError extends Error {
  constructor(readonly code: string) {
    super(code);
  }
}

/** Typing waits this long before it searches: each search sorts every match. */
const SEARCH_DELAY_MS = 200;

function useDebounced(value: string): string {
  const [settled, setSettled] = useState(value);
  useEffect(() => {
    const timer = setTimeout(() => setSettled(value), SEARCH_DELAY_MS);
    return () => clearTimeout(timer);
  }, [value]);
  return settled;
}

/** The Items matching the choices, a page at a time (keyset cursors from the backend). */
export function useItems(state: BrowseState) {
  const client = useQueryClient();
  const search = useDebounced(state.search.trim());

  // What a scan writes shows up while it runs, but not on every progress report.
  useEffect(() => {
    let timer: ReturnType<typeof setTimeout> | undefined;
    const refetch = () => {
      timer = undefined;
      // Only the first page again: refetching every page the user scrolled through would be
      // hundreds of calls during a scan. The rest load again as they scroll.
      client.setQueriesData<InfiniteData<ItemsPage, string | null>>({ queryKey: ["items"] }, (data) =>
        data && { pages: data.pages.slice(0, 1), pageParams: data.pageParams.slice(0, 1) },
      );
      void client.invalidateQueries({ queryKey: ["items"] });
    };
    const stop = events.indexChanged.listen(() => {
      timer ??= setTimeout(refetch, REFETCH_EVERY_MS);
    });
    return () => {
      clearTimeout(timer);
      unlistenLater(stop);
    };
  }, [client]);

  return useInfiniteQuery({
    queryKey: listKey({ ...state, search }),
    initialPageParam: null as string | null,
    queryFn: async ({ pageParam }): Promise<ItemsPage> => {
      const filter = buildFilter(state, Date.now());
      const page = { cursor: pageParam, limit: PAGE_SIZE };
      const result = search
        ? await commands.itemsSearch(search, filter, state.sort, page)
        : await commands.itemsQuery(filter, state.sort, page);
      if (result.status === "error") throw new BackendError(result.error.code);
      return result.data;
    },
    getNextPageParam: (last) => last.next,
    // Keep showing the old list while a new sort or filter loads: no flash of "empty".
    placeholderData: (previous) => previous,
  });
}
