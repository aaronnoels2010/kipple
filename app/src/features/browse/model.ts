// SPDX-License-Identifier: GPL-3.0-or-later
// What the browse screen's controls choose, and how that becomes a backend filter (ADR-0007:
// the UI sends Location IDs, category codes, sizes and times, never paths).
import {
  Archive,
  BookOpen,
  Braces,
  File,
  FileSpreadsheet,
  FileText,
  Film,
  Folder,
  Image,
  type LucideIcon,
  Monitor,
  Music,
  Package,
  Presentation,
  Type,
} from "lucide-react";

import type { ItemsFilter, ItemView, SortField, SortSpec, StatusFilter } from "../../bindings";

export type ViewMode = "list" | "grid";

export const SIZE_PRESETS = ["any", "small", "medium", "large"] as const;
export type SizePreset = (typeof SIZE_PRESETS)[number];
export const DATE_PRESETS = ["any", "week", "month", "year", "older"] as const;
export type DatePreset = (typeof DATE_PRESETS)[number];
export type StatusPreset = "any" | StatusFilter;

/** Everything the toolbar, the sidebar and the search box choose. */
export interface BrowseState {
  search: string;
  /** A Location chosen in the sidebar; `undefined` shows every Location. */
  location?: number;
  /** The folders opened one after the other, the one shown last. */
  folders: { id: number; name: string }[];
  /** Whether the current search stays inside `location`. A new search looks everywhere. */
  searchHere: boolean;
  category: string;
  size: SizePreset;
  date: DatePreset;
  status: StatusPreset;
  sort: SortSpec;
  view: ViewMode;
  /** Whether the selected Item shows its preview beside the list. */
  preview: boolean;
}

export const INITIAL_STATE: BrowseState = {
  search: "",
  folders: [],
  searchHere: false,
  category: "any",
  size: "any",
  date: "any",
  status: "any",
  sort: { field: "name", descending: false },
  view: "list",
  preview: true,
};

const MB = 1_000_000;
const DAY_MS = 86_400_000;

export const isSearching = (state: BrowseState): boolean => state.search.trim() !== "";

/** The Location the list shows; `undefined` for every one. A search leaves the chosen Location
 * unless the user asked to stay in it. */
export function shownLocation(state: BrowseState): number | undefined {
  return isSearching(state) && !state.searchHere ? undefined : state.location;
}

/** The folder the list shows; `undefined` for a whole Location. A search looks past it, and
 * clearing the search comes back to it. */
export function shownFolder(state: BrowseState): { id: number; name: string } | undefined {
  return isSearching(state) ? undefined : state.folders.at(-1);
}

/** The change that opens a folder: one step deeper, or a new start from a search result. */
export function openFolder(state: BrowseState, folder: Pick<ItemView, "id" | "name" | "location_id">): Partial<BrowseState> {
  return {
    search: "",
    // The search may have found it in another Location than the chosen one.
    location: state.location === undefined ? undefined : folder.location_id,
    folders: [...(isSearching(state) ? [] : state.folders), { id: folder.id, name: folder.name }],
  };
}

/** `state` with a change. Clearing the search also forgets that it stayed in one Location, and
 * choosing a Location leaves the folder. */
export function applyChange(state: BrowseState, change: Partial<BrowseState>): BrowseState {
  const next = { ...state, ...change };
  if ("location" in change && !change.folders) next.folders = [];
  return next.searchHere && !isSearching(next) ? { ...next, searchHere: false } : next;
}

/** The backend filter for the current choices; `now` is when date presets count back from. */
export function buildFilter(state: BrowseState, now: number): ItemsFilter {
  const size: Record<SizePreset, [number | null, number | null]> = {
    any: [null, null],
    small: [null, MB - 1],
    medium: [MB, 100 * MB],
    large: [100 * MB + 1, null],
  };
  const date: Record<DatePreset, [number | null, number | null]> = {
    any: [null, null],
    week: [now - 7 * DAY_MS, null],
    month: [now - 30 * DAY_MS, null],
    year: [now - 365 * DAY_MS, null],
    older: [null, now - 365 * DAY_MS],
  };
  const location = shownLocation(state);
  return {
    locations: location === undefined ? [] : [location],
    folder: shownFolder(state)?.id ?? null,
    categories: state.category === "any" ? [] : [state.category],
    min_size: size[state.size][0],
    max_size: size[state.size][1],
    modified_from: date[state.date][0],
    modified_to: date[state.date][1],
    statuses: state.status === "any" ? [] : [state.status],
  };
}

export function isFiltered(state: BrowseState): boolean {
  return state.category !== "any" || state.size !== "any" || state.date !== "any" || state.status !== "any";
}

/** The sort a column header or the sort menu picks: the same field flips direction. */
export function nextSort(current: SortSpec, field: SortField): SortSpec {
  return current.field === field
    ? { field, descending: !current.descending }
    : { field, descending: field === "modified" || field === "last_used" || field === "size" };
}

export const SORT_FIELDS = [
  { field: "name", label: "browse.sort.name" },
  { field: "size", label: "browse.sort.size" },
  { field: "modified", label: "browse.sort.modified" },
  { field: "last_used", label: "browse.sort.lastUsed" },
] as const satisfies readonly { field: SortField; label: string }[];

/** Type categories (ADR-0004 codes) with their label, icon and colour token. */
export const CATEGORIES = [
  { code: "images", label: "browse.category.images", icon: Image, color: "text-cat-image" },
  { code: "screenshots", label: "browse.category.screenshots", icon: Monitor, color: "text-cat-shot" },
  { code: "videos", label: "browse.category.videos", icon: Film, color: "text-cat-video" },
  { code: "audio", label: "browse.category.audio", icon: Music, color: "text-cat-audio" },
  { code: "documents", label: "browse.category.documents", icon: FileText, color: "text-cat-doc" },
  { code: "spreadsheets", label: "browse.category.spreadsheets", icon: FileSpreadsheet, color: "text-cat-doc" },
  { code: "presentations", label: "browse.category.presentations", icon: Presentation, color: "text-cat-doc" },
  { code: "pdfs", label: "browse.category.pdfs", icon: FileText, color: "text-cat-doc" },
  { code: "archives", label: "browse.category.archives", icon: Archive, color: "text-cat-archive" },
  { code: "installers", label: "browse.category.installers", icon: Package, color: "text-cat-installer" },
  { code: "code", label: "browse.category.code", icon: Braces, color: "text-cat-code" },
  { code: "fonts", label: "browse.category.fonts", icon: Type, color: "text-muted" },
  { code: "ebooks", label: "browse.category.ebooks", icon: BookOpen, color: "text-cat-doc" },
  { code: "other", label: "browse.category.other", icon: File, color: "text-muted" },
] as const satisfies readonly { code: string; label: string; icon: LucideIcon; color: string }[];

/** How a row's icon looks: folders by kind, everything else by type category. */
export function iconFor(item: Pick<ItemView, "kind" | "category">): { icon: LucideIcon; color: string } {
  if (item.kind === "dir") return { icon: Folder, color: "text-yolk-ink" };
  return CATEGORIES.find((c) => c.code === item.category) ?? { icon: File, color: "text-muted" };
}

/** A way to run a query, as TanStack Query keys it. */
export function listKey(state: BrowseState) {
  const { view: _view, preview: _preview, ...query } = state;
  return ["items", query] as const;
}
