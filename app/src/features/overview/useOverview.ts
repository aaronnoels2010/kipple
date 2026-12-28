// SPDX-License-Identifier: GPL-3.0-or-later
// What Overview shows besides the candidate summary (which Cleanup's hook already fetches):
// the stats (K-5.9), what the scans found, what the Trash holds and the latest History.
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useEffect } from "react";

import { commands, events, type HistoryBatch, type ScannedView, type StatsView, type TrashUsageView } from "../../bindings";
import { unlistenLater } from "../../events";
import { BackendError } from "../browse/useItems";

/** The days the sparkline covers. */
export const SPARK_DAYS = 30;
/** History items Overview lists. */
const RECENT = 3;

/** Unwraps a typed command result, so a failure shows as the query's error. */
async function data<T>(call: Promise<{ status: "ok"; data: T } | { status: "error"; error: { code: string } }>): Promise<T> {
  const result = await call;
  if (result.status === "error") throw new BackendError(result.error.code);
  return result.data;
}

/** Applies and undos change the stats and the Trash; they refetch with `["stats"]`. */
export function useStats() {
  return useQuery({
    queryKey: ["stats", "summary"],
    queryFn: (): Promise<StatsView> => data(commands.statsSummary(SPARK_DAYS)),
  });
}

/** What the Trash holds, read again when the user comes back: maybe from emptying it. */
export function useTrashUsage() {
  const client = useQueryClient();
  useEffect(() => {
    // Not a second time next to a running one: it adds up every file in the Trash.
    const back = () => void client.invalidateQueries({ queryKey: ["stats", "trash"] }, { cancelRefetch: false });
    window.addEventListener("focus", back);
    return () => window.removeEventListener("focus", back);
  }, [client]);
  return useQuery({
    queryKey: ["stats", "trash"],
    queryFn: (): Promise<TrashUsageView> => data(commands.trashUsage()),
  });
}

/** Files and bytes the scans found: refetched when a scan changed the index. */
export function useScanned() {
  const client = useQueryClient();
  useEffect(() => {
    const stop = events.indexChanged.listen(() => void client.invalidateQueries({ queryKey: ["stats", "scanned"] }));
    return () => unlistenLater(stop);
  }, [client]);
  return useQuery({
    queryKey: ["stats", "scanned"],
    queryFn: (): Promise<ScannedView> => data(commands.scannedTotals()),
  });
}

/** The latest batches (History refreshes them with `["history"]`). */
export function useRecentHistory() {
  return useQuery({
    queryKey: ["history", "recent"],
    queryFn: async (): Promise<HistoryBatch[]> => (await data(commands.historyList(null, [], RECENT))).batches,
  });
}

/**
 * The sparkline's points: bytes saved so far at the end of each of the last `days` days, ending
 * `today` (`YYYY-MM-DD`). The days before the window add up to `total` minus the window's days.
 */
export function savedSeries(stats: StatsView, today: string, days = SPARK_DAYS): number[] {
  const byDay = new Map(stats.days.map((d) => [d.day, d.bytes_reclaimed ?? 0]));
  const inWindow = stats.days.reduce((sum, d) => sum + (d.bytes_reclaimed ?? 0), 0);
  let running = (stats.bytes_reclaimed ?? 0) - inWindow;
  const end = parseDay(today);
  const series: number[] = [];
  for (let i = days - 1; i >= 0; i--) {
    const day = new Date(end.getFullYear(), end.getMonth(), end.getDate() - i);
    running += byDay.get(dayKey(day)) ?? 0;
    series.push(Math.max(0, running));
  }
  return series;
}

/** `YYYY-MM-DD` of a local date. */
export function dayKey(date: Date): string {
  const pad = (n: number) => String(n).padStart(2, "0");
  return `${date.getFullYear()}-${pad(date.getMonth() + 1)}-${pad(date.getDate())}`;
}

/** A `YYYY-MM-DD` day as a local date (midnight). */
export function parseDay(day: string): Date {
  const [y, m, d] = day.split("-").map(Number);
  return new Date(y ?? 1970, (m ?? 1) - 1, d ?? 1);
}

/** `morning`, `afternoon` or `evening`, for the greeting. */
export function partOfDay(hour: number): "morning" | "afternoon" | "evening" {
  return hour >= 5 && hour < 12 ? "morning" : hour >= 12 && hour < 18 ? "afternoon" : "evening";
}
