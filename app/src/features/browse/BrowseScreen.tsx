// SPDX-License-Identifier: GPL-3.0-or-later
import { useCallback, useMemo, useState } from "react";
import { FormattedMessage, useIntl } from "react-intl";

import { EmptyState } from "../../components/EmptyState";
import { useBrowseState } from "./BrowseProvider";
import { ItemGrid, ItemList } from "./ItemViews";
import { isFiltered, nextSort } from "./model";
import { ScanStatus } from "./ScanStatus";
import { Toolbar } from "./Toolbar";
import { BackendError, useItems } from "./useItems";
import { useLocations } from "./useLocations";
import { useScans } from "./useScans";

/** Browse (K-2.9): every Item in the index, filtered, sorted and searched, as a list or a grid. */
export function BrowseScreen() {
  const intl = useIntl();
  const { state, update } = useBrowseState();
  const locations = useLocations();
  const scans = useScans();
  const query = useItems(state);
  const [selectedId, setSelectedId] = useState<number>();

  const items = useMemo(() => query.data?.pages.flatMap((p) => p.items) ?? [], [query.data]);
  const { hasNextPage, isFetchingNextPage, fetchNextPage } = query;
  const loadMore = useCallback(() => {
    if (hasNextPage && !isFetchingNextPage) void fetchNextPage();
  }, [hasNextPage, isFetchingNextPage, fetchNextPage]);

  const view = {
    items,
    selectedId,
    onSelect: setSelectedId,
    hasMore: Boolean(hasNextPage),
    loadMore,
    label: intl.formatMessage({ id: "browse.list" }),
  };
  const noLocations = locations.data?.length === 0;
  const searching = state.search.trim() !== "";

  let body;
  if (query.isError) {
    body = (
      <p role="alert" className="rounded-md bg-comb-soft px-3 py-2 text-comb">
        <FormattedMessage id={query.error instanceof BackendError ? "browse.error.query" : "browse.error.unknown"} />
        <button type="button" onClick={() => void query.refetch()} className="ms-3 font-semibold underline">
          <FormattedMessage id="locations.retry" />
        </button>
      </p>
    );
  } else if (query.isPending) {
    body = <p className="text-muted">…</p>;
  } else if (items.length === 0) {
    const empty = noLocations
      ? { title: "empty.browse.title", body: "empty.browse.body" }
      : searching || isFiltered(state)
        ? { title: "browse.noMatches.title", body: "browse.noMatches.body" }
        : { title: "browse.empty.title", body: "browse.empty.body" };
    body = (
      <div className="grid flex-1 place-content-center">
        <EmptyState hen="nesting" title={<FormattedMessage id={empty.title} />} body={<FormattedMessage id={empty.body} />} />
      </div>
    );
  } else if (state.view === "grid") {
    body = <ItemGrid {...view} />;
  } else {
    body = <ItemList {...view} sort={state.sort} onSort={(field) => update({ sort: nextSort(state.sort, field) })} />;
  }

  return (
    <div className="flex min-h-0 flex-1 flex-col gap-3">
      <Toolbar />
      <ScanStatus scans={scans} locations={locations.data ?? []} />
      {body}
    </div>
  );
}
