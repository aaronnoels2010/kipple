// SPDX-License-Identifier: GPL-3.0-or-later
import type { AppSizeView, AppUseView, AppView } from "../../bindings";

export type AppSort = "size" | "lastUsed" | "name";
export const APP_SORTS: { sort: AppSort; label: string }[] = [
  { sort: "size", label: "apps.sort.size" },
  { sort: "lastUsed", label: "apps.sort.lastUsed" },
  { sort: "name", label: "apps.sort.name" },
];

/** An app nobody opened for this long is worth a second look. */
export const UNUSED_MONTHS = 6;

/** The list with the measured sizes filled in. */
export function withSizes(apps: AppView[], sizes: AppSizeView[] | undefined): AppView[] {
  const measured = new Map(sizes?.map((s) => [s.id, s.bytes]));
  return apps.map((app) => ({ ...app, bytes: app.bytes ?? measured.get(app.id) ?? null }));
}

/** Only an app with a record that is old enough: no record says nothing about its use. */
export function isUnused(app: AppView, now: number): boolean {
  if (app.last_used === null) return false;
  const limit = new Date(now);
  limit.setMonth(limit.getMonth() - UNUSED_MONTHS);
  return app.last_used < limit.getTime();
}

/** Biggest first, longest unused first, or by name. What isn't known comes last. */
export function sortApps(apps: AppView[], sort: AppSort): AppView[] {
  const byName = (a: AppView, b: AppView) => a.name.localeCompare(b.name);
  return [...apps].sort((a, b) => {
    if (sort === "size") return (b.bytes ?? -1) - (a.bytes ?? -1) || byName(a, b);
    if (sort === "lastUsed") return (a.last_used ?? Number.MAX_VALUE) - (b.last_used ?? Number.MAX_VALUE) || byName(a, b);
    return byName(a, b);
  });
}

/** The apps whose size is known, and their bytes together. */
export function total(apps: AppView[]): { count: number; bytes: number } {
  const known = apps.filter((a) => a.bytes !== null);
  return { count: known.length, bytes: known.reduce((sum, a) => sum + a.bytes!, 0) };
}

export type ActivitySort = "memory" | "cpu";
/** Rows on screen: the heaviest say enough. */
const ACTIVITY_SHOWN = 8;

export const sortActivity = (apps: AppUseView[], by: ActivitySort): AppUseView[] =>
  [...apps].sort((a, b) => (b[by] ?? 0) - (a[by] ?? 0) || a.name.localeCompare(b.name)).slice(0, ACTIVITY_SHOWN);
