// SPDX-License-Identifier: GPL-3.0-or-later
import { useQueryClient } from "@tanstack/react-query";
import { Check, Cloud, Trash2 } from "lucide-react";
import { type KeyboardEvent, useEffect, useId, useLayoutEffect, useMemo, useRef, useState } from "react";
import { FormattedMessage, useIntl } from "react-intl";

import {
  type CandidateView,
  type Coded,
  commands,
  type DuplicateCopy,
  type DuplicateGroupView,
  type KeepRulePreference,
} from "../../bindings";
import { formatBytes, trashName } from "../../i18n/format";
import { settingsPatch } from "../../screens/settingsPatch";
import { currentOs } from "../../shell/platform";
import { isTyping } from "../../shell/useShortcuts";
import type { Selection } from "./model";
import { groupsKey, useDuplicateGroups } from "./useCleanup";

const BUTTON = "inline-flex h-[30px] items-center gap-1.5 rounded-md px-3 text-[13px] font-semibold disabled:opacity-50";
const RULES = [
  { value: "in_documents", label: "cleanup.keepRule.inDocuments" },
  { value: "oldest", label: "cleanup.keepRule.oldest" },
  { value: "shortest_path", label: "cleanup.keepRule.shortestPath" },
] as const satisfies readonly { value: KeepRulePreference; label: string }[];

/** The copies of a group that would go: every one but the kept copy, placeholders left out. */
function extraCopies(group: DuplicateGroupView): DuplicateCopy[] {
  return group.copies.filter((c) => !c.keep && !c.item.is_placeholder);
}

/** The cleanup candidates a set of groups stands for, for the trash plan and its summary. */
export function groupSelection(groups: DuplicateGroupView[]): Selection {
  const selection = new Map<number, CandidateView>();
  for (const group of groups) {
    for (const copy of extraCopies(group)) {
      selection.set(copy.item.id, {
        item: copy.item,
        detector: "duplicate",
        confidence: "high",
        reason: "duplicate_of",
        params: {},
        reclaim_bytes: copy.item.size,
        group_id: group.id,
      });
    }
  }
  return selection;
}

/**
 * The duplicate resolver (K-5.8, DESIGN.md §8 "Duplicate group"): the copies of each group side
 * by side with a **Keep** marker, a keep rule for every group (Settings `keep_rule`: the detectors
 * run again with it), "Keep this" on any copy (it is pinned, so it stays kept), and the groups
 * the user ticks resolved together: their extra copies go to the Trash in one plan.
 *
 * The groups are a grid with one tab stop (WAI-ARIA grid pattern): a row per group, its first cell
 * the group's check box, then a cell per copy. The arrow keys, Home and End move the focus; Space
 * ticks the group, Enter or Space presses "Keep this one". On a copy, K keeps it and P never
 * suggests it (DESIGN.md §11).
 */
export function DuplicateResolver({
  onTrash,
  onError,
  busy,
}: {
  onTrash: (selection: Selection) => void;
  onError: (error: Coded) => void;
  busy: boolean;
}) {
  const intl = useIntl();
  const client = useQueryClient();
  const ruleId = useId();
  const query = useDuplicateGroups();
  const groups = useMemo(() => query.data?.pages.flatMap((p) => p.groups) ?? [], [query.data]);
  const [chosen, setChosen] = useState<ReadonlySet<number>>(new Set());
  const [rule, setRule] = useState<KeepRulePreference | null>(null);
  const trash = trashName(intl, currentOs());
  const gridRef = useRef<HTMLDivElement>(null);
  const hintId = useId();
  // The cell with the tab stop, and whether the focus must go back to it once the groups change
  // (keeping a copy removes the button that had the focus).
  const [active, setActive] = useState({ row: 0, col: 0 });
  const refocus = useRef(false);

  useEffect(() => {
    let mounted = true;
    commands
      .settingsGet()
      .then((r) => mounted && r.status === "ok" && setRule(r.data.keep_rule))
      .catch(() => {}); // outside Tauri
    return () => {
      mounted = false;
    };
  }, []);

  // Groups that went away (resolved, or a run dropped them) are no longer chosen.
  const present = useMemo(() => new Set(groups.map((g) => g.id)), [groups]);
  const picked = groups.filter((g) => chosen.has(g.id) && present.has(g.id));
  const selection = groupSelection(picked);
  const bytes = picked.reduce((sum, g) => sum + (g.reclaim_bytes ?? 0), 0);

  const changeRule = async (next: KeepRulePreference) => {
    setRule(next);
    const result = await commands.settingsSet(settingsPatch({ keep_rule: next })).catch(() => null);
    if (result?.status !== "ok") onError(result?.status === "error" ? result.error : { code: "unknown", params: {} });
  };

  const keep = async (group: DuplicateGroupView, copy: DuplicateCopy) => {
    refocus.current = gridRef.current?.contains(document.activeElement) ?? false;
    const result = await commands.duplicatesKeep(group.id, copy.item.id).catch(() => null);
    if (result?.status !== "ok") return onError(result?.status === "error" ? result.error : { code: "unknown", params: {} });
    // The group as it is now, in place; the candidate lists change too.
    client.setQueryData<typeof query.data>(groupsKey, (data) =>
      data && { ...data, pages: data.pages.map((p) => ({ ...p, groups: p.groups.map((g) => (g.id === group.id ? result.data : g)) })) },
    );
    void client.invalidateQueries({ queryKey: ["candidates"] });
  };

  const neverSuggest = async (copy: DuplicateCopy) => {
    const result = await commands.marksSet("never_suggest", { scope: "file", item_id: copy.item.id }).catch(() => null);
    if (result?.status !== "ok") return onError(result?.status === "error" ? result.error : { code: "unknown", params: {} });
    void client.invalidateQueries({ queryKey: groupsKey });
    void client.invalidateQueries({ queryKey: ["candidates"] });
  };

  // The tab stop stays on a cell that exists while groups come and go.
  const row = Math.min(active.row, Math.max(0, groups.length - 1));
  const col = Math.min(active.col, groups[row]?.copies.length ?? 0);
  const cellKey = (r: number, c: number) => `${r}:${c}`;
  const focusCell = (r: number, c: number) => {
    const target = gridRef.current?.querySelector<HTMLElement>(`[data-cell="${cellKey(r, c)}"]`);
    if (!target) return;
    setActive({ row: r, col: c });
    target.focus();
  };
  useLayoutEffect(() => {
    if (!refocus.current) return;
    refocus.current = false;
    focusCell(row, col);
  });

  const onGridKey = (e: KeyboardEvent) => {
    if (e.defaultPrevented || e.altKey || e.ctrlKey || e.metaKey || isTyping(e.target)) return;
    const at = (e.target as HTMLElement).closest<HTMLElement>("[data-cell]")?.dataset.cell?.split(":").map(Number);
    if (!at) return;
    const [r = 0, c = 0] = at;
    const lastCol = (n: number) => groups[n]?.copies.length ?? 0;
    const moves: Record<string, [number, number]> = {
      ArrowRight: [r, Math.min(c + 1, lastCol(r))],
      ArrowLeft: [r, Math.max(c - 1, 0)],
      ArrowDown: [Math.min(r + 1, groups.length - 1), c],
      ArrowUp: [Math.max(r - 1, 0), c],
      Home: [r, 0],
      End: [r, lastCol(r)],
    };
    const move = moves[e.key];
    if (move) {
      e.preventDefault();
      focusCell(move[0], Math.min(move[1], lastCol(move[0])));
      return;
    }
    const key = e.key.toLowerCase();
    const group = groups[r];
    const copy = group?.copies[c - 1];
    if ((key === "k" || key === "p") && !e.repeat) {
      e.preventDefault();
      if (!group || !copy) return;
      if (key === "p") void neverSuggest(copy);
      else if (!copy.keep && !copy.item.is_placeholder) void keep(group, copy);
    }
  };

  const toggle = (id: number) =>
    setChosen((now) => {
      const next = new Set(now);
      if (!next.delete(id)) next.add(id);
      return next;
    });
  const allChosen = groups.length > 0 && picked.length === groups.length;

  return (
    <div className="relative flex min-h-0 flex-1 flex-col gap-3">
      <div className="flex flex-wrap items-center gap-3">
        <label className="flex items-center gap-2">
          <input
            type="checkbox"
            disabled={groups.length === 0}
            checked={allChosen}
            ref={(el) => {
              if (el) el.indeterminate = picked.length > 0 && !allChosen;
            }}
            onChange={() => setChosen(allChosen ? new Set() : new Set(groups.map((g) => g.id)))}
          />
          <FormattedMessage id="cleanup.duplicates.selectAll" />
        </label>
        <label htmlFor={ruleId} className="ms-auto font-semibold">
          <FormattedMessage id="cleanup.keepRule" />
        </label>
        <select
          id={ruleId}
          value={rule ?? "in_documents"}
          disabled={rule === null}
          onChange={(e) => void changeRule(e.target.value as KeepRulePreference)}
          className="h-[30px] rounded-md border border-border bg-surface px-2"
        >
          {RULES.map((r) => (
            <option key={r.value} value={r.value}>
              {intl.formatMessage({ id: r.label })}
            </option>
          ))}
        </select>
      </div>
      {query.isError && (
        <p role="alert" className="rounded-md bg-comb-soft px-3 py-2 text-comb">
          <FormattedMessage id="cleanup.error.indexFailed" />
        </p>
      )}
      <p id={hintId} className="sr-only">
        <FormattedMessage id="cleanup.duplicates.hint" />
      </p>
      <div className="grid min-h-0 flex-1 content-start gap-3 overflow-auto pb-16">
        <div
          ref={gridRef}
          role="grid"
          aria-label={intl.formatMessage({ id: "cleanup.duplicates.groups" })}
          aria-describedby={hintId}
          aria-keyshortcuts="K P"
          aria-rowcount={groups.length}
          onKeyDown={onGridKey}
          onFocus={(e) => {
            const at = (e.target as HTMLElement).dataset.cell?.split(":").map(Number);
            if (at) setActive({ row: at[0] ?? 0, col: at[1] ?? 0 });
          }}
          className="grid content-start gap-3"
        >
          {groups.map((group, r) => (
            <Group
              key={group.id}
              row={r}
              tabStop={r === row ? col : null}
              group={group}
              chosen={chosen.has(group.id)}
              onToggle={() => toggle(group.id)}
              onKeep={(copy) => void keep(group, copy)}
            />
          ))}
        </div>
        {query.hasNextPage && (
          <div>
            <button
              type="button"
              disabled={query.isFetchingNextPage}
              onClick={() => void query.fetchNextPage()}
              className={`${BUTTON} border border-border bg-surface hover:bg-surface-2`}
            >
              <FormattedMessage id="cleanup.duplicates.more" />
            </button>
          </div>
        )}
        {query.isSuccess && groups.length === 0 && (
          <p className="text-muted">
            <FormattedMessage id="cleanup.none" />
          </p>
        )}
      </div>
      {picked.length > 0 && (
        <div className="absolute inset-x-2 bottom-2 flex items-center gap-3 rounded-[14px] bg-text py-2.5 ps-4 pe-2.5 text-bg shadow-3">
          <span role="status">
            <b>
              <FormattedMessage id="cleanup.duplicates.chosen" values={{ groups: picked.length, copies: selection.size }} />
            </b>
            <span className="ms-1.5 text-[12.5px] opacity-70">{formatBytes(intl, bytes)}</span>
          </span>
          <button
            type="button"
            disabled={busy || selection.size === 0}
            onClick={() => {
              onTrash(selection);
              setChosen(new Set());
            }}
            className={`${BUTTON} ms-auto bg-comb text-on-comb hover:bg-comb-hover`}
          >
            <Trash2 size={15} strokeWidth={1.9} aria-hidden="true" />
            <FormattedMessage id="cleanup.trash" values={{ count: selection.size, trash }} />
          </button>
        </div>
      )}
    </div>
  );
}

function Group({
  row,
  tabStop,
  group,
  chosen,
  onToggle,
  onKeep,
}: {
  row: number;
  /** The column of this row's tab stop, or null when the tab stop is in another row. */
  tabStop: number | null;
  group: DuplicateGroupView;
  chosen: boolean;
  onToggle: () => void;
  onKeep: (copy: DuplicateCopy) => void;
}) {
  const intl = useIntl();
  const headId = useId();
  const tab = (col: number) => (tabStop === col ? 0 : -1);
  return (
    <div
      role="row"
      aria-rowindex={row + 1}
      aria-labelledby={headId}
      className={`grid gap-3 rounded-lg border bg-surface p-3.5 shadow-1 ${chosen ? "border-yolk" : "border-border"}`}
    >
      <div role="gridcell" className="flex items-center gap-3">
        <input
          type="checkbox"
          data-cell={`${row}:0`}
          tabIndex={tab(0)}
          checked={chosen}
          onChange={onToggle}
          aria-label={intl.formatMessage({ id: "cleanup.duplicates.choose" }, { copies: group.copies.length })}
        />
        <span id={headId}>
          <b>
            <FormattedMessage id="cleanup.duplicates.copies" values={{ count: group.copies.length }} />
          </b>{" "}
          <span className="font-mono text-xs text-muted">
            <FormattedMessage id="cleanup.duplicates.each" values={{ size: formatBytes(intl, group.size ?? 0) }} />
          </span>
        </span>
      </div>
      <div role="presentation" className="grid gap-2 [grid-template-columns:repeat(auto-fill,minmax(180px,1fr))]">
        {group.copies.map((copy, i) => {
          const col = i + 1;
          // A placeholder can't be the copy kept: the last check before trashing reads it.
          const button = !copy.keep && !copy.item.is_placeholder;
          return (
            <div
              key={copy.item.id}
              role="gridcell"
              data-cell={button ? undefined : `${row}:${col}`}
              tabIndex={button ? undefined : tab(col)}
              className={`grid content-start gap-1 rounded-md border p-2.5 ${copy.keep ? "border-sage bg-sage-soft" : "border-border"} ${
                copy.item.is_placeholder ? "opacity-60" : ""
              }`}
            >
              {copy.keep ? (
                <span className="inline-flex items-center gap-1 justify-self-start rounded-full bg-sage px-2 text-[12px] font-semibold text-bg">
                  <Check size={13} strokeWidth={2.2} aria-hidden="true" />
                  <FormattedMessage id="cleanup.duplicates.keep" />
                </span>
              ) : (
                <button
                  type="button"
                  data-cell={button ? `${row}:${col}` : undefined}
                  tabIndex={button ? tab(col) : -1}
                  disabled={copy.item.is_placeholder}
                  aria-keyshortcuts="K"
                  onClick={() => onKeep(copy)}
                  aria-label={intl.formatMessage({ id: "cleanup.duplicates.keepThis.name" }, { name: copy.item.name })}
                  className="justify-self-start rounded-full border border-border px-2 text-[12px] font-semibold hover:bg-surface-2 disabled:opacity-50"
                >
                  <FormattedMessage id="cleanup.duplicates.keepThis" />
                </button>
              )}
              <b className="truncate text-[12.5px]" title={copy.item.name}>
                {copy.item.name}
              </b>
              <span className="truncate font-mono text-[11.5px] text-muted" title={copy.item.path}>
                {copy.item.path}
              </span>
              {copy.item.is_placeholder && (
                <span className="inline-flex items-center gap-1 text-[12px] text-sky">
                  <Cloud size={13} strokeWidth={1.9} aria-hidden="true" />
                  <FormattedMessage id="browse.status.placeholder" />
                </span>
              )}
            </div>
          );
        })}
      </div>
    </div>
  );
}
