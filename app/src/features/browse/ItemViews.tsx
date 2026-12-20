// SPDX-License-Identifier: GPL-3.0-or-later
// The two ways to look at Items: a list and a grid. Both are virtualised: only the rows on
// screen (plus a few) exist, however many Items are loaded, so a 1M-Item index scrolls smoothly.
// Focus stays on the list; the selected row is announced with `aria-activedescendant`.
import { useVirtualizer } from "@tanstack/react-virtual";
import { CloudOff, HardDriveDownload } from "lucide-react";
import { type DragEvent, type KeyboardEvent, type ReactNode, useEffect, useMemo, useRef, useState } from "react";
import { FormattedMessage, type IntlShape, useIntl } from "react-intl";

import type { ItemView, SortField, SortSpec } from "../../bindings";
import { formatBytes } from "../../i18n/format";
import { carriesItems } from "../move/drag";
import { formatDate } from "./format";
import { iconFor, SORT_FIELDS } from "./model";
import { useElementWidth } from "./useElementWidth";
import { useListNavigation } from "./useListNavigation";

const ROW_HEIGHT = 40;
const TILE_WIDTH = 148;
const TILE_HEIGHT = 128;
/** Start loading the next page when the screen gets this close to the end of the loaded Items. */
const LOAD_AHEAD = 60;
const OVERSCAN = 10;

interface ViewProps {
  items: ItemView[];
  selectedId: number | undefined;
  onSelect: (id: number) => void;
  onOpen: (id: number) => void;
  onReveal: (id: number) => void;
  /** Space: toggle Quick Look for this Item. */
  onQuickLook?: (id: number) => void;
  /** Whether more Items can be loaded, and how. */
  hasMore: boolean;
  loadMore: () => void;
  label: string;
  /** Moves by drag & drop (K-7.1): rows drag, folder rows take drops. Off when not given. */
  drag?: DragProps;
}

export interface DragProps {
  onDragStart: (e: DragEvent, item: ItemView) => void;
  onDrop: (e: DragEvent, item: ItemView) => void;
  /** What Cut holds: shown faded until it is pasted. */
  cutIds: ReadonlySet<number>;
}

/** The drag & drop handlers of one row or tile, and whether a drag hovers over it. */
function useDrag(drag: DragProps | undefined) {
  const [over, setOver] = useState<number>();
  const handlers = (item: ItemView) => {
    if (!drag || isDimmed(item)) return {};
    const start = { draggable: true, onDragStart: (e: DragEvent) => drag.onDragStart(e, item) };
    if (item.kind !== "dir") return start;
    const takes = (e: DragEvent) => {
      if (!carriesItems(e.dataTransfer)) return false;
      e.preventDefault();
      e.dataTransfer.dropEffect = "move";
      return true;
    };
    return {
      ...start,
      onDragEnter: (e: DragEvent) => takes(e) && setOver(item.id),
      onDragOver: takes,
      onDragLeave: (e: DragEvent) => {
        if (!e.currentTarget.contains(e.relatedTarget as Node | null)) setOver((id) => (id === item.id ? undefined : id));
      },
      onDrop: (e: DragEvent) => {
        setOver(undefined);
        drag.onDrop(e, item);
      },
    };
  };
  const look = (item: ItemView) =>
    `${over === item.id ? "outline-2 -outline-offset-2 outline-yolk outline-dashed" : ""} ${drag?.cutIds.has(item.id) ? "opacity-50" : ""}`;
  return { handlers, look };
}

const rowId = (id: number) => `item-${id}`;

/** Cloud-only and offline Items can't be opened, so they look different (DESIGN.md §8). */
const isDimmed = (item: ItemView) => item.offline || item.is_placeholder;
/** A folder has no size of its own to show. */
const sizeText = (intl: IntlShape, item: ItemView) => (item.kind === "dir" ? "" : formatBytes(intl, item.size ?? 0));

function Icon({ item, size }: { item: ItemView; size: number }) {
  const { icon: Glyph, color } = iconFor(item);
  return <Glyph size={size} strokeWidth={1.7} aria-hidden="true" className={`shrink-0 ${color}`} />;
}

/** Cloud-only and offline Items can't be opened, so they look different (DESIGN.md §8). */
function StatusMark({ item }: { item: ItemView }) {
  const intl = useIntl();
  if (item.offline) {
    return <CloudOff size={14} strokeWidth={1.9} aria-label={intl.formatMessage({ id: "browse.status.offline" })} role="img" className="shrink-0 text-muted" />;
  }
  if (item.is_placeholder) {
    return (
      <HardDriveDownload size={14} strokeWidth={1.9} aria-label={intl.formatMessage({ id: "browse.status.placeholder" })} role="img" className="shrink-0 text-sky" />
    );
  }
  return null;
}

/** The scrolling box with the keyboard handling both views share. */
function useBrowseView({ items, selectedId, onSelect, onOpen, onReveal, onQuickLook, hasMore, loadMore, columns, rowHeight }: ViewProps & { columns: number; rowHeight: number }) {
  const scrollRef = useRef<HTMLDivElement>(null);
  const selected = useMemo(() => items.findIndex((i) => i.id === selectedId), [items, selectedId]);
  const rows = Math.ceil(items.length / columns);
  const virtualizer = useVirtualizer({
    count: rows,
    getScrollElement: () => scrollRef.current,
    estimateSize: () => rowHeight,
    overscan: OVERSCAN,
  });
  const visible = virtualizer.getVirtualItems();

  const lastVisibleRow = visible.at(-1)?.index ?? -1;
  useEffect(() => {
    if (hasMore && (lastVisibleRow + 1) * columns >= items.length - LOAD_AHEAD) loadMore();
  }, [hasMore, loadMore, lastVisibleRow, columns, items.length]);

  const { scrollToIndex } = virtualizer;
  useEffect(() => {
    if (selected >= 0) scrollToIndex(Math.floor(selected / columns));
  }, [selected, columns, scrollToIndex]);

  const onKeyDown = useListNavigation({
    selected,
    count: items.length,
    columns,
    getPageRows: () => Math.max(1, Math.floor((scrollRef.current?.clientHeight ?? 0) / rowHeight) - 1),
    select: (index) => {
      const item = items[index];
      if (item) onSelect(item.id);
    },
    onOpen: (index) => {
      const item = items[index];
      if (item) onOpen(item.id);
    },
    onReveal: (index) => {
      const item = items[index];
      if (item) onReveal(item.id);
    },
    onQuickLook: (index) => {
      const item = items[index];
      if (item) onQuickLook?.(item.id);
    },
  });
  return { scrollRef, virtualizer, visible, rows, onKeyDown, selected };
}

const SCROLLER = "min-h-0 flex-1 overflow-auto rounded-lg border border-border bg-surface focus-visible:outline-offset-[-2px]";

function Scroller({
  scrollRef,
  height,
  label,
  activeId,
  onKeyDown,
  children,
}: {
  scrollRef: React.RefObject<HTMLDivElement | null>;
  height: number;
  label: string;
  activeId: string | undefined;
  onKeyDown: (e: KeyboardEvent) => void;
  children: ReactNode;
}) {
  return (
    <div
      ref={scrollRef}
      role="listbox"
      tabIndex={0}
      aria-label={label}
      aria-activedescendant={activeId}
      onKeyDown={onKeyDown}
      className={SCROLLER}
    >
      <div className="relative w-full" style={{ height }}>
        {children}
      </div>
    </div>
  );
}

const COLUMNS = "grid-cols-[minmax(0,1fr)_84px_112px_112px]";

function SortHeader({ field, label, sort, onSort, className = "" }: { field: SortField; label: string; sort: SortSpec; onSort: (field: SortField) => void; className?: string }) {
  const active = sort.field === field;
  return (
    <button
      type="button"
      onClick={() => onSort(field)}
      className={`flex h-8 items-center gap-1 rounded-sm px-1 text-xs font-semibold text-muted hover:text-text ${active ? "text-text" : ""} ${className}`}
    >
      <FormattedMessage id={label} />
      {active && (
        <>
          <span aria-hidden="true">{sort.descending ? "↓" : "↑"}</span>
          <span className="sr-only">
            <FormattedMessage id={sort.descending ? "browse.sort.descendingText" : "browse.sort.ascendingText"} />
          </span>
        </>
      )}
    </button>
  );
}

export function ItemList(props: ViewProps & { sort: SortSpec; onSort: (field: SortField) => void }) {
  const intl = useIntl();
  const { scrollRef, virtualizer, visible, onKeyDown, selected } = useBrowseView({ ...props, columns: 1, rowHeight: ROW_HEIGHT });
  const { items, selectedId, onSelect, onOpen, sort, onSort, label } = props;
  const drag = useDrag(props.drag);
  return (
    <div className="flex min-h-0 flex-1 flex-col gap-1.5">
      <div className={`grid ${COLUMNS} items-center gap-3 px-3`} role="presentation">
        {SORT_FIELDS.map(({ field, label: text }) => (
          <SortHeader key={field} field={field} label={text} sort={sort} onSort={onSort} className={field === "name" ? "justify-self-start" : "justify-self-end"} />
        ))}
      </div>
      <Scroller
        scrollRef={scrollRef}
        height={virtualizer.getTotalSize()}
        label={label}
        activeId={selected >= 0 && selectedId !== undefined ? rowId(selectedId) : undefined}
        onKeyDown={onKeyDown}
      >
        {visible.map((row) => {
          const item = items[row.index];
          if (!item) return null;
          const active = item.id === selectedId;
          return (
            <div
              key={item.id}
              id={rowId(item.id)}
              role="option"
              aria-selected={active}
              onClick={() => onSelect(item.id)}
              onDoubleClick={() => onOpen(item.id)}
              {...drag.handlers(item)}
              title={item.path}
              className={`absolute inset-x-0 grid ${COLUMNS} items-center gap-3 border-b border-border px-3 ${
                active ? "bg-yolk-soft" : "hover:bg-surface-2"
              } ${isDimmed(item) ? "text-muted" : ""} ${drag.look(item)}`}
              style={{ height: ROW_HEIGHT, transform: `translateY(${row.start}px)` }}
            >
              <span className="flex min-w-0 items-center gap-2.5">
                <Icon item={item} size={18} />
                <span className="truncate">{item.name}</span>
                <StatusMark item={item} />
              </span>
              <span className="justify-self-end text-muted tabular-nums">{sizeText(intl, item)}</span>
              <span className="justify-self-end text-muted tabular-nums">{formatDate(intl, item.modified)}</span>
              <span className="justify-self-end text-muted tabular-nums">{formatDate(intl, item.last_used)}</span>
            </div>
          );
        })}
      </Scroller>
    </div>
  );
}

export function ItemGrid(props: ViewProps) {
  const intl = useIntl();
  const widthRef = useRef<HTMLDivElement>(null);
  const width = useElementWidth(widthRef);
  const columns = Math.max(1, Math.floor((width - 2) / TILE_WIDTH));
  const { scrollRef, virtualizer, visible, onKeyDown, selected } = useBrowseView({ ...props, columns, rowHeight: TILE_HEIGHT });
  const { items, selectedId, onSelect, onOpen, label } = props;
  const drag = useDrag(props.drag);
  return (
    <div ref={widthRef} className="flex min-h-0 flex-1 flex-col">
      <Scroller
        scrollRef={scrollRef}
        height={virtualizer.getTotalSize()}
        label={label}
        activeId={selected >= 0 && selectedId !== undefined ? rowId(selectedId) : undefined}
        onKeyDown={onKeyDown}
      >
        {visible.map((row) => (
          <div
            key={row.index}
            role="presentation"
            className="absolute inset-x-0 flex"
            style={{ height: TILE_HEIGHT, transform: `translateY(${row.start}px)` }}
          >
            {items.slice(row.index * columns, (row.index + 1) * columns).map((item) => {
              const active = item.id === selectedId;
              return (
                <div
                  key={item.id}
                  id={rowId(item.id)}
                  role="option"
                  aria-selected={active}
                  onClick={() => onSelect(item.id)}
                  onDoubleClick={() => onOpen(item.id)}
                  {...drag.handlers(item)}
                  title={item.path}
                  className={`m-1 flex w-[140px] flex-col items-center justify-center gap-1.5 rounded-md border px-2 py-2 text-center ${
                    active ? "border-yolk bg-yolk-soft" : "border-transparent hover:bg-surface-2"
                  } ${isDimmed(item) ? "text-muted" : ""} ${drag.look(item)}`}
                >
                  <Icon item={item} size={36} />
                  <span className="line-clamp-2 w-full break-words">{item.name}</span>
                  <span className="flex items-center gap-1 text-xs text-muted">
                    {sizeText(intl, item)}
                    <StatusMark item={item} />
                  </span>
                </div>
              );
            })}
          </div>
        ))}
      </Scroller>
    </div>
  );
}
