// SPDX-License-Identifier: GPL-3.0-or-later

/** One kind of cleanup suggestion the first scan turned up. */
export interface QuickWin {
  /** The detector's message ID (its name). */
  label: string;
  count: number;
  bytes: number;
}

/**
 * The biggest cleanup suggestions after the first scan, or `undefined` while they aren't known.
 *
 * Hook boundary: the detector commands (`candidates_summary`) aren't on this branch yet. K-5.6
 * wires this to them; until then the quick-wins step says where suggestions will show up.
 */
export function useQuickWins(): QuickWin[] | undefined {
  return undefined;
}
