// SPDX-License-Identifier: GPL-3.0-or-later
import { useMemo } from "react";
import { FormattedMessage, useIntl } from "react-intl";

import { parseCsv } from "./csv";
import { Notice } from "./Notice";
import { ExcerptView } from "./TextPreview";

/** The first rows of a table, from the first 256 KB of the file. */
export const CSV_ROWS = 200;
const CSV_BYTES = 256 * 1024;

export function CsvPreview({ url, onOpenDefault }: { url: string; onOpenDefault?: () => void }) {
  return (
    <ExcerptView url={url} maxBytes={CSV_BYTES} onOpenDefault={onOpenDefault}>
      {(excerpt) => <CsvTable text={excerpt.text} truncated={excerpt.truncated} />}
    </ExcerptView>
  );
}

function CsvTable({ text, truncated }: { text: string; truncated: boolean }) {
  const intl = useIntl();
  const table = useMemo(() => parseCsv(text, CSV_ROWS), [text]);
  if (table.rows.length === 0) return <Notice>{intl.formatMessage({ id: "preview.empty" })}</Notice>;
  const [head, ...body] = table.rows;
  const more = table.moreRows || truncated;
  return (
    <div className="grid h-full min-h-0 grid-rows-[1fr_auto] gap-2">
      <div
        // Reachable by keyboard so a wide table scrolls.
        tabIndex={0}
        role="region"
        aria-label={intl.formatMessage({ id: "preview.csv.label" })}
        className="min-h-0 overflow-auto rounded-md border border-border focus-visible:outline-2 focus-visible:outline-focus"
      >
        <table className="w-full border-collapse text-left text-sm">
          <thead className="sticky top-0 bg-surface-2">
            <tr>
              {head!.map((cell, i) => (
                <th key={i} scope="col" className="border-b border-border px-3 py-1.5 font-semibold">
                  {cell}
                </th>
              ))}
            </tr>
          </thead>
          <tbody>
            {body.map((row, r) => (
              <tr key={r} className="odd:bg-surface even:bg-surface-2/40">
                {row.map((cell, c) => (
                  <td key={c} className="max-w-[28ch] truncate px-3 py-1">
                    {cell}
                  </td>
                ))}
              </tr>
            ))}
          </tbody>
        </table>
      </div>
      {more && (
        <p className="text-sm text-muted">
          <FormattedMessage id="preview.csv.truncated" values={{ rows: table.rows.length }} />
        </p>
      )}
    </div>
  );
}
