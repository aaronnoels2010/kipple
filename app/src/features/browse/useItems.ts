// SPDX-License-Identifier: GPL-3.0-or-later
import { type InfiniteData, useInfiniteQuery, useQueryClient } from "@tanstack/react-query";
import { useEffect, useState } from "react";

import { commands, events, type ItemsPage } from "../../bindings";
import { unlistenLater } from "../../events";
import { type BrowseState, buildFilter, listKey } from "./model";

/** Rows per request: a screen holds ~30, so a page is several screens of scrolling. */
export const PAGE_SIZE = 300;
/** Pages kept in memory at once (K-8.4). Scrolling on loads the next page and drops the first,
 * scrolling back loads it again: a list holds at most 3,000 Items (about 1 MB) however far it
 * is scrolled. Keeping every page would hold about 320 MB for a 1M-Item list (≈320 bytes per
 * Item, measured), over the app's memory budget. */
export const MAX_PAGES = 10;
/** A scan reports ten times a second; the lists refetch at most this often. */
const REFETCH_EVERY_MS = 1500;

export class BackendError extends Error {
  constructor(readonly code: string) {
    super(code);
  }
}

/** Typing waits this long before it searches: each search sorts every match. */
const SEARCH_DELAY_MS = 200;

/** `value` once it has been the same for `delay` ms. */
export function useDebounced<T>(value: T, delay = SEARCH_DELAY_MS): T {
  const [settled, setSettled] = useState(value);
  useEffect(() => {
    const timer = setTimeout(() => setSettled(value), delay);
    return () => clearTimeout(timer);
  }, [value, delay]);
  return settled;
}

/** Where a page starts. The keyset cursors only lead forward, so each page also remembers the
 * page before it: that is how a page dropped by `maxPages` is found again when scrolling back. */
export interface PageParam {
  /** The backend's cursor; `null` for the first page. */
  cursor: string | null;
  /** How many Items come before this page in the whole list. */
  start: number;
  /** The page before this one, `null` for the first page. */
  prev: PageParam | null;
}

export const FIRST_PAGE: PageParam = { cursor: null, start: 0, prev: null };

export function nextPageParam(last: ItemsPage, lastParam: PageParam): PageParam | undefined {
  return last.next === null ? undefined : { cursor: last.next, start: lastParam.start + last.items.length, prev: lastParam };
}

export function previousPageParam(firstParam: PageParam): PageParam | undefined {
  return firstParam.prev ?? undefined;
}

/** The Items matching the choices, a page at a time (keyset cursors from the backend), at most
 * [`MAX_PAGES`] of them in memory. */
export function useItems(state: BrowseState) {
  const client = useQueryClient();
  // The query, its key and its filter all use the settled text: which Locations a list covers
  // depends on whether it is a search.
  const settled = { ...state, search: useDebounced(state.search.trim()) };

  // What a scan writes shows up while it runs, but not on every progress report.
  useEffect(() => {
    let timer: ReturnType<typeof setTimeout> | undefined;
    const refetch = () => {
      timer = undefined;
      // Only the first loaded page again: refetching every page the user scrolled through would
      // be up to MAX_PAGES calls during a scan. The rest load again as they scroll.
      client.setQueriesData<InfiniteData<ItemsPage, PageParam>>({ queryKey: ["items"] }, (data) =>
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
    queryKey: listKey(settled),
    initialPageParam: FIRST_PAGE,
    queryFn: async ({ pageParam }): Promise<ItemsPage> => {
      const filter = buildFilter(settled, Date.now());
      const page = { cursor: pageParam.cursor, limit: PAGE_SIZE };
      const result = settled.search
        ? await commands.itemsSearch(settled.search, filter, settled.sort, page)
        : await commands.itemsQuery(filter, settled.sort, page);
      if (result.status === "error") throw new BackendError(result.error.code);
      return result.data;
    },
    getNextPageParam: (last, _all, lastParam) => nextPageParam(last, lastParam),
    getPreviousPageParam: (_first, _all, firstParam) => previousPageParam(firstParam),
    maxPages: MAX_PAGES,
    // Keep showing the old list while a new sort or filter loads: no flash of "empty". Not
    // another folder's: a second double-click would open one of its rows from the wrong place.
    placeholderData: (previous, query) => (query?.queryKey[1].folders.at(-1)?.id === settled.folders.at(-1)?.id ? previous : undefined),
  });
}
