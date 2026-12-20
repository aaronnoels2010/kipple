// SPDX-License-Identifier: GPL-3.0-or-later
import { Trash2 } from "lucide-react";
import { FormattedMessage, useIntl } from "react-intl";

import type { BatchReportView } from "../../bindings";
import { formatBytes, trashName } from "../../i18n/format";
import { currentOs } from "../../shell/platform";

/**
 * The Trash reminder after a cleanup (DESIGN.md §9 "Review → Apply"), under the toast with Undo:
 * what went to the Trash, and that the space comes back only once the Trash is emptied. What was
 * left out is the skipped banner's (K-4.10).
 */
export function TrashReminder({ report, onDismiss }: { report: BatchReportView; onDismiss: () => void }) {
  const intl = useIntl();
  const trash = trashName(intl, currentOs());
  const done = report.done ?? 0;
  return (
    <div role="status" className="flex items-start gap-3 rounded-lg border border-border bg-yolk-soft px-4 py-3">
      <Trash2 size={18} strokeWidth={1.9} aria-hidden="true" className="mt-0.5 shrink-0 text-yolk-ink" />
      <div className="grid min-w-0 flex-1 gap-0.5">
        <b>
          <FormattedMessage id="cleanup.trashed.title" values={{ count: done, size: formatBytes(intl, report.bytes_done ?? 0), trash }} />
        </b>
        <span className="text-muted">
          <FormattedMessage id="cleanup.trashed.reminder" values={{ trash }} />
        </span>
      </div>
      <button type="button" onClick={onDismiss} className="rounded-sm font-semibold underline">
        <FormattedMessage id="open.dismiss" />
      </button>
    </div>
  );
}
