// SPDX-License-Identifier: GPL-3.0-or-later
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { act, renderHook, waitFor } from "@testing-library/react";
import type { ReactNode } from "react";
import { afterEach, describe, expect, it } from "vitest";

import type { ItemView, ItemsPage } from "../../bindings";
import { itemAt } from "./ItemViews";
import { INITIAL_STATE } from "./model";
import { FIRST_PAGE, MAX_PAGES, nextPageParam, PAGE_SIZE, previousPageParam, useItems } from "./useItems";

const PAGES = MAX_PAGES + 5;

function item(id: number): ItemView {
  return {
    id,
    location_id: 1,
    path: `/x/${id}`,
    name: `${id}`,
    kind: "file",
    size: 1,
    created: null,
    modified: null,
    last_used: null,
    category: "documents",
    is_hidden: false,
    is_placeholder: false,
    is_screenshot: false,
    offline: false,
  };
}

/** Page `k` (cursor `"k"`, the first one `null`) holds Items k*PAGE_SIZE+1 and on. */
function page(k: number): ItemsPage {
  return {
    items: Array.from({ length: PAGE_SIZE }, (_, i) => item(k * PAGE_SIZE + i + 1)),
    next: k + 1 < PAGES ? String(k + 1) : null,
  };
}

function backend() {
  const cursors: (string | null)[] = [];
  mockIPC((cmd, args) => {
    if (cmd !== "items_query") return null;
    const cursor = (args as { page: { cursor: string | null } }).page.cursor;
    cursors.push(cursor);
    return page(cursor === null ? 0 : Number(cursor));
  });
  return cursors;
}

function wrapper({ children }: { children: ReactNode }) {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  return <QueryClientProvider client={client}>{children}</QueryClientProvider>;
}

describe("useItems keeps a window of pages (K-8.4)", () => {
  afterEach(() => clearMocks());

  it("chains page params forward and back", () => {
    const second = nextPageParam(page(0), FIRST_PAGE)!;
    expect(second).toEqual({ cursor: "1", start: PAGE_SIZE, prev: FIRST_PAGE });
    expect(previousPageParam(second)).toBe(FIRST_PAGE);
    expect(previousPageParam(FIRST_PAGE)).toBeUndefined();
    expect(nextPageParam({ items: [item(1)], next: null }, second)).toBeUndefined();
  });

  it("drops the first pages while scrolling on and loads them again scrolling back", async () => {
    const cursors = backend();
    const { result } = renderHook(() => useItems(INITIAL_STATE), { wrapper });
    await waitFor(() => expect(result.current.data?.pages).toHaveLength(1));
    /** One fetch, and the render that shows it (under load the render can lag the promise). */
    const fetched = async (fetch: () => Promise<unknown>) => {
      const [calls, data] = [cursors.length, result.current.data];
      await act(fetch);
      await waitFor(() => expect(result.current.data).not.toBe(data));
      await waitFor(() => expect(result.current.isFetching).toBe(false));
      expect(cursors.length).toBe(calls + 1);
    };

    while (result.current.hasNextPage) {
      await fetched(() => result.current.fetchNextPage());
    }
    let data = result.current.data!;
    expect(data.pages).toHaveLength(MAX_PAGES);
    expect(data.pageParams[0]!.start).toBe((PAGES - MAX_PAGES) * PAGE_SIZE);
    expect(data.pages[0]!.items[0]!.id).toBe((PAGES - MAX_PAGES) * PAGE_SIZE + 1);
    expect(result.current.hasNextPage).toBe(false);
    expect(result.current.hasPreviousPage).toBe(true);

    await fetched(() => result.current.fetchPreviousPage());
    data = result.current.data!;
    expect(cursors.at(-1)).toBe(String(PAGES - MAX_PAGES - 1));
    expect(data.pages).toHaveLength(MAX_PAGES);
    expect(data.pageParams[0]!.start).toBe((PAGES - MAX_PAGES - 1) * PAGE_SIZE);
    // The last page went to make room: it loads again on the way down.
    expect(result.current.hasNextPage).toBe(true);

    while (result.current.hasPreviousPage) {
      await fetched(() => result.current.fetchPreviousPage());
    }
    data = result.current.data!;
    expect(cursors.at(-1)).toBeNull();
    expect(data.pageParams[0]!.start).toBe(0);
    expect(data.pages[0]!.items[0]!.id).toBe(1);
  });

  it("finds a row of the whole list in the loaded window", () => {
    const items = [item(601), item(602)];
    expect(itemAt(items, 600, 599)).toBeUndefined();
    expect(itemAt(items, 600, 600)?.id).toBe(601);
    expect(itemAt(items, 600, 601)?.id).toBe(602);
    expect(itemAt(items, 600, 602)).toBeUndefined();
  });
});
