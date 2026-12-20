// SPDX-License-Identifier: GPL-3.0-or-later
import { FormattedMessage } from "react-intl";

import { shortcutLabel } from "../../shell/platform";
import { planErrorKey } from "../plans/planErrors";
import { useMove } from "./MoveProvider";

/**
 * What the last move action did: Cut holds files, a paste needs a folder, a move finished or
 * failed. A status line in Browse, not a toast: History's toast with Undo (K-4.10) replaces the
 * "done" line.
 */
export function MoveNoticeBar() {
  const move = useMove();
  const notice = move?.notice;
  if (!move || !notice) return null;
  const failed = notice.kind === "failed" || notice.kind === "needsFolder";
  let text;
  if (notice.kind === "cut") {
    text = <FormattedMessage id="move.cut" values={{ count: notice.count, paste: shortcutLabel("V") }} />;
  } else if (notice.kind === "needsFolder") {
    text = <FormattedMessage id="move.paste.needsFolder" />;
  } else if (notice.kind === "failed") {
    text = <FormattedMessage id={planErrorKey(notice.error.code)} values={notice.error.params} />;
  } else {
    const { done, skipped, failed: failures } = notice.report;
    text =
      (skipped ?? 0) + (failures ?? 0) === 0 ? (
        <FormattedMessage id="move.done" values={{ count: done ?? 0, folder: notice.folder }} />
      ) : (
        <FormattedMessage id="move.partial" values={{ done: done ?? 0, skipped: skipped ?? 0, failed: failures ?? 0 }} />
      );
  }
  return (
    <p
      role={failed ? "alert" : "status"}
      className={`flex items-center justify-between gap-3 rounded-md px-3 py-2 ${failed ? "bg-comb-soft text-comb" : "bg-surface-2"}`}
    >
      <span>{text}</span>
      <button type="button" onClick={notice.kind === "cut" ? move.clearCut : move.dismissNotice} className="rounded-sm font-semibold underline">
        <FormattedMessage id={notice.kind === "cut" ? "move.cut.cancel" : "open.dismiss"} />
      </button>
    </p>
  );
}
