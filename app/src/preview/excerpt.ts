// SPDX-License-Identifier: GPL-3.0-or-later
// Reads the start of a file through its preview URL: text, code, CSV and Markdown only ever
// need the first N KB (a Range request, so a 2 GB log costs the same as a note).

export interface Excerpt {
  text: string;
  /** The file goes on past what was read. */
  truncated: boolean;
}

/** The file size from `Content-Range: bytes 0-1023/5000`; `null` when unknown. */
function totalFrom(response: Response): number | null {
  const range = response.headers.get("Content-Range");
  const total = range ? /\/(\d+)$/.exec(range)?.[1] : response.headers.get("Content-Length");
  return total ? Number(total) : null;
}

export async function fetchExcerpt(url: string, maxBytes: number, signal?: AbortSignal): Promise<Excerpt> {
  const response = await fetch(url, { headers: { Range: `bytes=0-${maxBytes - 1}` }, signal });
  if (!response.ok) throw new Error(`preview request failed: ${response.status}`);
  const bytes = new Uint8Array(await response.arrayBuffer()).subarray(0, maxBytes);
  const total = totalFrom(response);
  const truncated = total === null ? bytes.length >= maxBytes : total > bytes.length;
  // `stream: true` leaves a character cut by the limit out instead of showing a broken one.
  const text = new TextDecoder("utf-8").decode(bytes, { stream: truncated });
  return { text, truncated };
}
