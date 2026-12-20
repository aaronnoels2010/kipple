// SPDX-License-Identifier: GPL-3.0-or-later
import { ChevronRight, File, Folder } from "lucide-react";
import { type KeyboardEvent, useEffect, useMemo, useRef, useState } from "react";
import { FormattedMessage, useIntl } from "react-intl";

import type { TidyFolderView } from "../../bindings";
import { type TreeRow, visibleRows } from "./model";

/** The folder-tree preview (ARIA tree, one tab stop). Arrow keys move, Right and Left open and
 * close a folder (or step into it and out to its parent), Home and End jump. */
export function TidyTree({ folders }: { folders: TidyFolderView[] }) {
  const intl = useIntl();
  // Folders at the top are open, so the first look shows where files go.
  const [expanded, setExpanded] = useState<Set<number>>(
    () => new Set(folders.flatMap((f, i) => (f.depth === 0 ? [i] : []))),
  );
  const rows = useMemo(() => visibleRows(folders, expanded), [folders, expanded]);
  const [active, setActive] = useState(0);
  const refs = useRef<Map<string, HTMLElement>>(new Map());
  const focusKey = useRef<string | null>(null);
  const current = Math.min(active, rows.length - 1);

  useEffect(() => {
    if (focusKey.current) refs.current.get(focusKey.current)?.focus();
    focusKey.current = null;
  });

  const move = (to: number) => {
    const next = Math.max(0, Math.min(rows.length - 1, to));
    setActive(next);
    focusKey.current = rows[next]?.key ?? null;
  };
  const toggle = (index: number, open: boolean) =>
    setExpanded((set) => {
      const next = new Set(set);
      if (open) next.add(index);
      else next.delete(index);
      return next;
    });
  const parentOf = (at: number) => {
    const level = rows[at]?.level ?? 0;
    for (let i = at - 1; i >= 0; i--) if ((rows[i]?.level ?? 0) < level) return i;
    return at;
  };

  function onKeyDown(e: KeyboardEvent) {
    const row = rows[current];
    if (!row) return;
    switch (e.key) {
      case "ArrowDown":
        move(current + 1);
        break;
      case "ArrowUp":
        move(current - 1);
        break;
      case "Home":
        move(0);
        break;
      case "End":
        move(rows.length - 1);
        break;
      case "ArrowRight":
        if (row.kind === "folder" && row.expandable && !row.expanded) toggle(row.index, true);
        else move(current + 1);
        break;
      case "ArrowLeft":
        if (row.kind === "folder" && row.expanded) toggle(row.index, false);
        else move(parentOf(current));
        break;
      case "Enter":
      case " ":
        if (row.kind === "folder" && row.expandable) toggle(row.index, !row.expanded);
        break;
      default:
        return;
    }
    e.preventDefault();
  }

  return (
    <div
      role="tree"
      aria-label={intl.formatMessage({ id: "tidy.tree.label" })}
      onKeyDown={onKeyDown}
      className="overflow-auto rounded-lg border border-border bg-surface p-1.5"
    >
      {rows.map((row, i) => (
        <Row
          key={row.key}
          row={row}
          tabbable={i === current}
          setRef={(el) => (el ? refs.current.set(row.key, el) : refs.current.delete(row.key))}
          onFocus={() => setActive(i)}
          onToggle={() => row.kind === "folder" && row.expandable && toggle(row.index, !row.expanded)}
        />
      ))}
    </div>
  );
}

function Row({
  row,
  tabbable,
  setRef,
  onFocus,
  onToggle,
}: {
  row: TreeRow;
  tabbable: boolean;
  setRef: (el: HTMLElement | null) => void;
  onFocus: () => void;
  onToggle: () => void;
}) {
  const intl = useIntl();
  const base =
    "flex min-h-[30px] items-center gap-2 rounded-md px-2 focus-visible:outline-offset-[-2px] hover:bg-surface-2";
  const indent = { paddingInlineStart: `${8 + (row.level - 1) * 20}px` };
  if (row.kind === "file") {
    return (
      <div role="treeitem" aria-level={row.level} aria-selected={false} ref={setRef} tabIndex={tabbable ? 0 : -1} onFocus={onFocus} style={indent} className={`${base} text-muted`}>
        <File size={15} strokeWidth={1.9} aria-hidden="true" className="shrink-0" />
        <span className="truncate">{row.name}</span>
      </div>
    );
  }
  if (row.kind === "more") {
    return (
      <div role="treeitem" aria-level={row.level} aria-selected={false} ref={setRef} tabIndex={tabbable ? 0 : -1} onFocus={onFocus} style={indent} className={`${base} text-muted italic`}>
        <FormattedMessage id="tidy.tree.more" values={{ count: row.count }} />
      </div>
    );
  }
  const { folder } = row;
  return (
    <div
      role="treeitem"
      aria-level={row.level}
      aria-selected={false}
      aria-expanded={row.expandable ? row.expanded : undefined}
      ref={setRef}
      tabIndex={tabbable ? 0 : -1}
      onFocus={onFocus}
      onClick={onToggle}
      style={indent}
      className={`${base} cursor-default font-[550]`}
    >
      <ChevronRight
        size={15}
        strokeWidth={1.9}
        aria-hidden="true"
        className={`shrink-0 transition-transform rtl:-scale-x-100 ${row.expandable ? "" : "invisible"} ${row.expanded ? "rotate-90 rtl:-rotate-90" : ""}`}
      />
      <Folder size={16} strokeWidth={1.9} aria-hidden="true" className="shrink-0 text-yolk-ink" />
      <span className="truncate">{folder.name}</span>
      {folder.is_new && (
        <span className="rounded-sm bg-yolk-soft px-1.5 text-[12px] font-semibold text-yolk-ink">
          <FormattedMessage id="tidy.tree.new" />
        </span>
      )}
      <span className="ms-auto shrink-0 text-muted">{intl.formatMessage({ id: "common.files" }, { count: folder.total })}</span>
    </div>
  );
}
