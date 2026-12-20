// SPDX-License-Identifier: GPL-3.0-or-later
import { foundDetectors } from "../cleanup/model";
import { useCandidateSummary } from "../cleanup/useCleanup";

/** One kind of cleanup suggestion the first scan turned up. */
export interface QuickWin {
  /** The detector's code: Cleanup opens on its chip. */
  detector: string;
  /** The detector's message ID (its name). */
  label: string;
  count: number;
  bytes: number;
}

/** How many kinds the quick-wins step lists. */
const SHOWN = 4;

/**
 * The biggest cleanup suggestions after the first scan (from `candidates_summary`, as Cleanup's
 * chips), or `undefined` while they aren't known. Empty while the detectors haven't found any.
 */
export function useQuickWins(): QuickWin[] | undefined {
  const summary = useCandidateSummary();
  if (!summary.data) return undefined;
  return foundDetectors(summary.data)
    .map(({ code, label, count, bytes }) => ({ detector: code, label, count, bytes }))
    .sort((a, b) => b.bytes - a.bytes)
    .slice(0, SHOWN);
}
