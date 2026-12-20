// SPDX-License-Identifier: GPL-3.0-or-later
import type { HistoryBatch } from "../../bindings";

/** The sources History can be filtered by (DESIGN.md §10), in the order the chips show. */
export const SOURCES = ["cleanup", "rename", "tidy", "move", "undo"] as const;
export type Source = (typeof SOURCES)[number];

export interface Day {
  /** `YYYY-MM-DD` in local time: the group's key. */
  key: string;
  /** Local midnight of the day, in ms. */
  start: number;
  batches: HistoryBatch[];
}

function dayKey(ms: number): { key: string; start: number } {
  const d = new Date(ms);
  const start = new Date(d.getFullYear(), d.getMonth(), d.getDate()).getTime();
  const pad = (n: number) => String(n).padStart(2, "0");
  return { key: `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}`, start };
}

/** Batches (newest first) grouped by the local day they ran, keeping the order. */
export function groupByDay(batches: HistoryBatch[]): Day[] {
  const days: Day[] = [];
  for (const batch of batches) {
    const { key, start } = dayKey(batch.created_at ?? 0);
    const last = days.at(-1);
    if (last?.key === key) last.batches.push(batch);
    else days.push({ key, start, batches: [batch] });
  }
  return days;
}

/** "today", "yesterday" or `null` (show the date) for a day, seen from `now`. */
export function relativeDay(start: number, now: number): "today" | "yesterday" | null {
  const today = dayKey(now).start;
  if (start === today) return "today";
  // Local midnight a day earlier (DST days are 23 or 25 hours long).
  const d = new Date(today);
  const yesterday = new Date(d.getFullYear(), d.getMonth(), d.getDate() - 1).getTime();
  return start === yesterday ? "yesterday" : null;
}

/** A finished batch with something done can be undone; a running or interrupted one is
 * recovered instead, and a rolled-back one is already put back. */
export const canUndo = (b: HistoryBatch) => (b.status === "completed" || b.status === "partial") && (b.done ?? 0) > 0;

/** Operations the batch left out (skipped, failed or not known). */
export const leftOut = (b: HistoryBatch) => (b.skipped ?? 0) + (b.failed ?? 0) + (b.unknown ?? 0);
