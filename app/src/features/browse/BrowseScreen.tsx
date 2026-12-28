// SPDX-License-Identifier: GPL-3.0-or-later
import { type DragEvent, useCallback, useEffect, useMemo, useRef, useState } from "react";
import { ExternalLink, FolderInput, FolderSearch, PencilLine, Scissors, Trash2 } from "lucide-react";
import { FormattedMessage, useIntl } from "react-intl";

import { EmptyState } from "../../components/EmptyState";
import { rescueFocus } from "../../components/focus";
import { Kbd } from "../../components/Kbd";
import type { ItemView } from "../../bindings";
import { useBrowseState } from "./BrowseProvider";
import { ConfirmOpenDialog } from "./ConfirmOpenDialog";
import { QuickLook } from "./QuickLook";
import { ItemGrid, ItemList } from "./ItemViews";
import { FolderPath, isFolderUp } from "./FolderPath";
import { isFiltered, isSearching, nextSort, openFolder, shownFolder, shownLocation } from "./model";
import { SearchScope } from "./SearchScope";
import { ScanStatus } from "./ScanStatus";
import { Toolbar } from "./Toolbar";
import { BackendError, useItems } from "./useItems";
import { useLocations } from "./useLocations";
import { useOpenItem } from "./useOpenItem";
import { InlineRename } from "../rename/InlineRename";
import { MoveNoticeBar } from "../move/MoveNoticeBar";
import { type MoveTarget, useMove } from "../move/MoveProvider";
import { currentOs, hasModifier, shortcutLabel } from "../../shell/platform";
import { locationName } from "./format";
import { TrashDialog } from "../plans/TrashDialog";
import { trashName } from "../../i18n/format";
import { useScans } from "./useScans";

/** Browse (K-2.9): every Item in the index, filtered, sorted and searched, as a list or a grid. */
/** `onRename` sends Items to the Rename screen. */
export function BrowseScreen({ onRename }: { onRename?: (itemIds: number[]) => void } = {}) {
  const intl = useIntl();
  const { state, update } = useBrowseState();
  const locations = useLocations();
  const scans = useScans();
  const query = useItems(state);
  const [selectedId, setSelectedId] = useState<number>();
  const opener = useOpenItem();
  const [renaming, setRenaming] = useState<number>();
  // Where the focus was when the rename bar opened: it goes back there when the bar closes, not
  // to the page.
  const renameFrom = useRef<HTMLElement | null>(null);
  const startRename = (id: number) => {
    renameFrom.current = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    setRenaming(id);
  };
  const stopRename = useCallback(() => {
    const from = renameFrom.current;
    renameFrom.current = null;
    if (from?.isConnected) from.focus();
    setRenaming(undefined);
  }, []);
  const move = useMove();
  const [trashing, setTrashing] = useState<number[] | null>(null);
  const closeTrash = useCallback(() => setTrashing(null), []);

  // The loaded pages only (at most MAX_PAGES): `offset` Items come before them.
  const items = useMemo(() => query.data?.pages.flatMap((p) => p.items) ?? [], [query.data]);
  const folder = shownFolder(state);
  /** A folder opens here; anything else in its own app. */
  const open = (id: number) => {
    const item = items.find((i) => i.id === id);
    if (item?.kind !== "dir") return void opener.open(id);
    setSelectedId(undefined);
    update(openFolder(state, item));
  };
  /** Back to the folder at `depth` (0 = the whole Location), with the one left selected. */
  const goUp = (depth: number) => {
    setSelectedId(state.folders[depth]?.id);
    update({ folders: state.folders.slice(0, depth) });
    focusFiles();
  };
  const offset = query.data?.pageParams[0]?.start ?? 0;
  const { hasNextPage, isFetchingNextPage, fetchNextPage, hasPreviousPage, isFetchingPreviousPage, fetchPreviousPage } = query;
  const loadMore = useCallback(() => {
    if (hasNextPage && !isFetchingNextPage) void fetchNextPage();
  }, [hasNextPage, isFetchingNextPage, fetchNextPage]);
  const loadPrevious = useCallback(() => {
    if (hasPreviousPage && !isFetchingPreviousPage) void fetchPreviousPage();
  }, [hasPreviousPage, isFetchingPreviousPage, fetchPreviousPage]);

  const view = {
    items,
    selectedId,
    onSelect: setSelectedId,
    onOpen: open,
    onReveal: (id: number) => void opener.reveal(id),
    onQuickLook: () => update({ preview: !state.preview }),
    offset,
    hasMore: Boolean(hasNextPage),
    loadMore,
    hasPrevious: Boolean(hasPreviousPage),
    loadPrevious,
    label: intl.formatMessage({ id: "browse.list" }),
    drag: move && {
      onDragStart: (e: DragEvent, item: ItemView) => move.startDrag(e, [item]),
      onDrop: (e: DragEvent, item: ItemView) => move.drop(e, { destination: { kind: "item", id: item.id }, name: item.name }),
      cutIds: new Set(move.clipboard.map((i) => i.id)),
    },
  };
  const selected = items.find((i) => i.id === selectedId);
  /** Where a paste goes: the selected folder, else the Location Browse shows. */
  const pasteTarget = (): MoveTarget | null => {
    if (selected?.kind === "dir" && !selected.offline && !move?.clipboard.some((i) => i.id === selected.id)) {
      return { destination: { kind: "item", id: selected.id }, name: selected.name };
    }
    if (folder && !move?.clipboard.some((i) => i.id === folder.id)) return { destination: { kind: "item", id: folder.id }, name: folder.name };
    const location = locations.data?.find((l) => l.id === shownLocation(state) && l.enabled && l.online);
    return location ? { destination: { kind: "location", id: location.id }, name: locationName(location) } : null;
  };
  // An online-only file is never touched, and an offline one can't be (DESIGN.md §9).
  const canTrash = selected !== undefined && !selected.is_placeholder && !selected.offline;
  const noLocations = locations.data?.length === 0;
  const searching = isSearching(state);
  // When the selected file goes (trashed, moved), so do its action buttons: if one had the
  // focus, it goes back to the files rather than being lost to the page (K-8.5).
  const screenRef = useRef<HTMLDivElement>(null);
  // An empty folder has no list: the way back is the next best.
  const files = () => screenRef.current?.querySelector<HTMLElement>('[role="listbox"], [role="grid"]') ?? screenRef.current?.querySelector<HTMLElement>("nav button");
  const focusFiles = () => files()?.focus();
  const hasSelection = selected !== undefined;
  useEffect(() => {
    if (!hasSelection) rescueFocus(files());
  }, [hasSelection]);
  // A list goes away and comes back around an empty folder. Only once a folder was opened: the
  // first list must not take the focus when the app starts.
  const wentIn = useRef(false);
  if (folder) wentIn.current = true;
  useEffect(() => {
    if (wentIn.current) rescueFocus(files());
  }, [folder?.id, items.length]);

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
    body = (
      <p role="status" className="text-muted">
        <FormattedMessage id="browse.loading" />
      </p>
    );
  } else if (items.length === 0) {
    const empty = noLocations
      ? { title: "empty.browse.title", body: "empty.browse.body" }
      : searching || isFiltered(state)
        ? { title: "browse.noMatches.title", body: "browse.noMatches.body" }
        : folder
          ? { title: "browse.emptyFolder.title", body: "browse.emptyFolder.body" }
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
    <div
      ref={screenRef}
      className="flex min-h-0 flex-1 flex-col gap-3"
      onKeyDown={(e) => {
        const target = e.target as HTMLElement;
        const field = target.closest("input, textarea, select, .cm-editor");
        // Not when a player, the text view or a field is using Escape itself.
        if (e.key === "Escape" && state.preview && !e.defaultPrevented && !field && !target.closest("video, audio")) update({ preview: false });
        if (folder && !field && isFolderUp(e.nativeEvent)) {
          e.preventDefault();
          goUp(state.folders.length - 1);
        }
        // F2 renames the selected Item in place (K-6.5), wherever the focus is outside a field.
        if (e.key === "F2" && selectedId !== undefined && !field) {
          e.preventDefault();
          startRename(selectedId);
        }
        // Cut and paste move files (K-7.1). Not in a field: there they cut and paste text.
        if (move && !field && hasModifier(e.nativeEvent) && !e.altKey && !e.shiftKey) {
          const key = e.key.toLowerCase();
          if (key === "x" && selected) {
            e.preventDefault();
            move.cut([selected]);
          } else if (key === "v" && move.clipboard.length > 0) {
            e.preventDefault();
            move.paste(pasteTarget());
          }
        }
        // Delete / ⌫ opens the dry run of Move to Trash (DESIGN.md §11).
        if ((e.key === "Delete" || e.key === "Backspace") && selected && canTrash && !field && !e.defaultPrevented) {
          e.preventDefault();
          setTrashing([selected.id]);
        }
      }}
    >
      <Toolbar />
      <SearchScope locations={locations.data ?? []} />
      <FolderPath locations={locations.data ?? []} onGo={goUp} />
      <ScanStatus scans={scans} locations={locations.data ?? []} />
      <MoveNoticeBar />
      {opener.error && (
        <p role="alert" className="flex items-center justify-between gap-3 rounded-md bg-comb-soft px-3 py-2 text-comb">
          <FormattedMessage id={opener.error} />
          <button type="button" onClick={opener.dismissError} className="rounded-sm font-semibold underline">
            <FormattedMessage id="open.dismiss" />
          </button>
        </p>
      )}
      <div className="flex min-h-0 flex-1 gap-3">
        <div className="flex min-h-0 min-w-0 flex-1 flex-col gap-3">{body}</div>
        {state.preview && selected && (
          <QuickLook
            item={selected}
            onOpenDefault={() => open(selected.id)}
            onClose={() => {
              update({ preview: false });
              focusFiles();
            }}
          />
        )}
      </div>
      {renaming !== undefined && items.find((i) => i.id === renaming) && (
        <InlineRename key={renaming} item={items.find((i) => i.id === renaming)!} onClose={stopRename} />
      )}
      {selectedId !== undefined && (
        <div role="toolbar" aria-label={intl.formatMessage({ id: "open.actions" })} className="flex gap-2">
          <ActionButton icon={ExternalLink} label="open.action.open" keys="Enter" onClick={() => open(selectedId)} />
          <ActionButton icon={FolderSearch} label="open.action.reveal" keys="R" onClick={() => void opener.reveal(selectedId)} />
          <ActionButton icon={PencilLine} label="rename.action.rename" keys="F2" onClick={() => startRename(selectedId)} />
          {move && selected && (
            <>
              <ActionButton icon={Scissors} label="move.action.cut" keys={shortcutLabel("X")} onClick={() => move.cut([selected])} />
              <ActionButton icon={FolderInput} label="move.action.moveTo" onClick={() => move.moveTo([selected])} />
            </>
          )}
          <ActionButton
            icon={Trash2}
            label="trash.action"
            values={{ trash: trashName(intl, currentOs()) }}
            keys={intl.formatMessage({ id: "trash.action.key" }, { os: currentOs() })}
            disabled={!canTrash}
            onClick={() => selected && setTrashing([selected.id])}
          />
        </div>
      )}
      {onRename && items.length > 0 && (
        <div>
          <button
            type="button"
            onClick={() => onRename(items.map((i) => i.id))}
            className="inline-flex h-[34px] items-center gap-2 rounded-md border border-border bg-surface px-3 font-semibold shadow-1 hover:bg-surface-2"
          >
            <PencilLine size={16} strokeWidth={1.9} aria-hidden="true" />
            <FormattedMessage id="rename.action.renameListed" values={{ count: items.length }} />
          </button>
        </div>
      )}
      <ConfirmOpenDialog request={opener.pending} onConfirm={opener.confirm} onCancel={opener.cancel} />
      <TrashDialog itemIds={trashing} itemName={(id) => items.find((i) => i.id === id)?.name} onClose={closeTrash} />
    </div>
  );
}

function ActionButton({
  icon: Icon,
  label,
  keys,
  onClick,
  disabled,
  values,
}: {
  icon: typeof ExternalLink;
  label: string;
  values?: Record<string, string>;
  keys?: string;
  onClick: () => void;
  disabled?: boolean;
}) {
  return (
    <button
      type="button"
      onClick={onClick}
      disabled={disabled}
      className="inline-flex h-[34px] items-center gap-2 rounded-md border border-border bg-surface px-3 font-semibold shadow-1 hover:bg-surface-2 disabled:opacity-50"
    >
      <Icon size={16} strokeWidth={1.9} aria-hidden="true" />
      <FormattedMessage id={label} values={values} />
      {keys && <Kbd>{keys}</Kbd>}
    </button>
  );
}
