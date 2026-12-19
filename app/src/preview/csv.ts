// SPDX-License-Identifier: GPL-3.0-or-later
// A small CSV/TSV reader for the table preview: RFC 4180 quoting, the delimiter guessed from
// the first line, and a row limit so a huge file costs nothing.

const DELIMITERS = [",", ";", "\t", "|"] as const;

/** The delimiter that splits the first line into the most fields (outside quotes). */
export function guessDelimiter(text: string): string {
  const firstLine = text.split(/\r?\n/, 1)[0] ?? "";
  let best: string = ",";
  let bestCount = 0;
  for (const delimiter of DELIMITERS) {
    let count = 0;
    let quoted = false;
    for (const char of firstLine) {
      if (char === '"') quoted = !quoted;
      else if (char === delimiter && !quoted) count++;
    }
    if (count > bestCount) {
      best = delimiter;
      bestCount = count;
    }
  }
  return best;
}

export interface Table {
  rows: string[][];
  /** More rows followed than were read. */
  moreRows: boolean;
}

/** Reads at most `maxRows` rows. Blank lines are skipped; a quote opens a field only at its start. */
export function parseCsv(text: string, maxRows: number, delimiter = guessDelimiter(text)): Table {
  const rows: string[][] = [];
  let row: string[] = [];
  let field = "";
  let quoted = false;
  let atFieldStart = true;
  let moreRows = false;

  const endRow = () => {
    row.push(field);
    field = "";
    atFieldStart = true;
    const blank = row.length === 1 && row[0] === "";
    if (!blank) rows.push(row);
    row = [];
  };

  for (let i = 0; i < text.length; i++) {
    const char = text[i]!;
    if (quoted) {
      if (char === '"') {
        if (text[i + 1] === '"') {
          field += '"';
          i++;
        } else quoted = false;
      } else field += char;
    } else if (char === '"' && atFieldStart) {
      quoted = true;
      atFieldStart = false;
    } else if (char === delimiter) {
      row.push(field);
      field = "";
      atFieldStart = true;
    } else if (char === "\n" || char === "\r") {
      if (char === "\r" && text[i + 1] === "\n") i++;
      endRow();
      if (rows.length >= maxRows) {
        // Anything non-blank after the limit means there is more.
        moreRows = text.slice(i + 1).trim() !== "";
        return { rows, moreRows };
      }
    } else {
      field += char;
      atFieldStart = false;
    }
  }
  if (field !== "" || row.length > 0) endRow();
  if (rows.length > maxRows) {
    rows.length = maxRows;
    moreRows = true;
  }
  return { rows, moreRows };
}
