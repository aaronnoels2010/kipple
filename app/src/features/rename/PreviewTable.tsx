// SPDX-License-Identifier: GPL-3.0-or-later
import { useVirtualizer } from "@tanstack/react-virtual";
import { useRef } from "react";
import { FormattedMessage, useIntl } from "react-intl";

import type { Coded, RenameRowView } from "../../bindings";
import { issueKey } from "./messages";
import { diffParts } from "./model";

const ROW_HEIGHT = 40;
const COLUMNS = "grid grid-cols-[minmax(0,1fr)_minmax(0,1fr)_minmax(0,1fr)] gap-3 px-3";

/** The words of an issue code; a code this build doesn't know gets the generic message. */
export function useIssueText() {
  const intl = useIntl();
  return (issue: Coded) => {
    const values = Object.fromEntries(Object.entries(issue.params).map(([k, v]) => [k, v ?? ""]));
    return intl.formatMessage({ id: issueKey(issue.code) }, values);
  };
}

function Before({ row }: { row: RenameRowView }) {
  const d = diffParts(row.old_name, row.new_name);
  return (
    <span className="truncate" title={row.old_name}>
      {d.prefix}
      {d.before && <span className="rounded-sm bg-comb-soft px-px text-comb line-through">{d.before}</span>}
      {d.suffix}
    </span>
  );
}

function After({ row }: { row: RenameRowView }) {
  const d = diffParts(row.old_name, row.new_name);
  if (!row.changed) {
    return (
      <span className="truncate text-muted">
        <FormattedMessage id="rename.unchanged" />
      </span>
    );
  }
  return (
    <span className="truncate" title={row.new_name}>
      {d.prefix}
      {d.after && <mark className="rounded-sm bg-yolk-soft px-px font-semibold text-text">{d.after}</mark>}
      {d.suffix}
    </span>
  );
}

/** The live before → after table. Virtualised: a batch of 10 000 renders only the rows in view.
 * A row with an issue is marked and says why; the engine skips it when applying. */
export function PreviewTable({ rows }: { rows: RenameRowView[] }) {
  const intl = useIntl();
  const issueText = useIssueText();
  const scrollRef = useRef<HTMLDivElement>(null);
  const virtualizer = useVirtualizer({
    count: rows.length,
    getScrollElement: () => scrollRef.current,
    estimateSize: () => ROW_HEIGHT,
    overscan: 8,
  });
  return (
    <div role="table" aria-label={intl.formatMessage({ id: "rename.table.label" })} aria-rowcount={rows.length + 1} className="flex min-h-0 flex-1 flex-col rounded-lg border border-border bg-surface">
      <div role="row" className={`${COLUMNS} border-b border-border py-2 text-[12px] font-semibold text-muted`}>
        <span role="columnheader">
          <FormattedMessage id="rename.table.before" />
        </span>
        <span role="columnheader">
          <FormattedMessage id="rename.table.after" />
        </span>
        <span role="columnheader">
          <FormattedMessage id="rename.table.issues" />
        </span>
      </div>
      <div ref={scrollRef} className="min-h-0 flex-1 overflow-auto">
        <div style={{ height: virtualizer.getTotalSize(), position: "relative" }}>
          {virtualizer.getVirtualItems().map((v) => {
            const row = rows[v.index]!;
            const blocked = row.issues.length > 0;
            return (
              <div
                key={row.item_id}
                role="row"
                aria-rowindex={v.index + 2}
                data-issue={blocked || undefined}
                style={{ position: "absolute", top: 0, left: 0, right: 0, height: v.size, transform: `translateY(${v.start}px)` }}
                className={`${COLUMNS} items-center border-b border-border/50 ${blocked ? "bg-comb-soft" : ""}`}
              >
                <span role="cell" className="flex min-w-0">
                  <Before row={row} />
                </span>
                <span role="cell" className="flex min-w-0">
                  <After row={row} />
                </span>
                <span role="cell" className="min-w-0 truncate text-[13px] text-comb" title={row.issues.map(issueText).join(" ")}>
                  {row.issues.map(issueText).join(" ")}
                </span>
              </div>
            );
          })}
        </div>
      </div>
    </div>
  );
}
