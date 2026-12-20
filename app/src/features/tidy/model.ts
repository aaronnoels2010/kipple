// SPDX-License-Identifier: GPL-3.0-or-later
import { Archive, Images, type LucideIcon, Shapes } from "lucide-react";
import type { IntlShape } from "react-intl";

import type { CategoryFolder, TidyFolderView } from "../../bindings";

/** The type categories, by code, with the message of the folder name on disk. */
export const CATEGORY_FOLDER_KEYS = {
  images: "tidy.folder.images",
  screenshots: "tidy.folder.screenshots",
  videos: "tidy.folder.videos",
  audio: "tidy.folder.audio",
  documents: "tidy.folder.documents",
  spreadsheets: "tidy.folder.spreadsheets",
  presentations: "tidy.folder.presentations",
  pdfs: "tidy.folder.pdfs",
  archives: "tidy.folder.archives",
  installers: "tidy.folder.installers",
  code: "tidy.folder.code",
  fonts: "tidy.folder.fonts",
  ebooks: "tidy.folder.ebooks",
  other: "tidy.folder.other",
} as const;

/** Why the planner leaves an item where it is, by code, with its message. */
export const SKIP_KEYS: Record<string, string> = {
  not_a_file: "tidy.skip.notAFile",
  hidden: "tidy.skip.hidden",
  placeholder: "tidy.skip.placeholder",
  os_metadata: "tidy.skip.osMetadata",
  protected: "tidy.skip.protected",
  in_use: "tidy.skip.inUse",
  not_in_root: "tidy.skip.notInRoot",
  other_volume: "tidy.skip.otherVolume",
  wrong_type: "tidy.skip.wrongType",
  missing_date: "tidy.skip.missingDate",
  no_folder_name: "tidy.skip.noFolderName",
  destination_taken: "tidy.skip.destinationTaken",
  destination_redirected: "tidy.skip.destinationRedirected",
  path_too_long: "tidy.skip.pathTooLong",
};

export interface PresetInfo {
  id: "sort_by_type" | "archive_by_date" | "photos_by_date_taken";
  icon: LucideIcon;
  title: string;
  body: string;
  /** The kind of Location it is usually run on (`LocationView.kind`). */
  usualKind: string;
}

export const PRESETS: readonly PresetInfo[] = [
  { id: "sort_by_type", icon: Shapes, title: "tidy.preset.sortByType.title", body: "tidy.preset.sortByType.body", usualKind: "desktop" },
  { id: "archive_by_date", icon: Archive, title: "tidy.preset.archiveByDate.title", body: "tidy.preset.archiveByDate.body", usualKind: "downloads" },
  { id: "photos_by_date_taken", icon: Images, title: "tidy.preset.photosByDateTaken.title", body: "tidy.preset.photosByDateTaken.body", usualKind: "pictures" },
];

/** The folder names in the user's language. They are text on disk, so they come from the locale
 * and not from the backend. */
export function categoryFolders(intl: IntlShape): CategoryFolder[] {
  return Object.entries(CATEGORY_FOLDER_KEYS).map(([category, id]) => ({ category, name: intl.formatMessage({ id }) }));
}

/** One line of the preview tree. */
export type TreeRow =
  | { kind: "folder"; key: string; level: number; index: number; folder: TidyFolderView; expandable: boolean; expanded: boolean }
  | { kind: "file"; key: string; level: number; name: string }
  | { kind: "more"; key: string; level: number; count: number };

/** The rows to show: a folder's sub-folders and files only while it is expanded. `expanded` holds
 * the indexes of the open folders (the planner sends them in tree order, with their depth). */
export function visibleRows(folders: readonly TidyFolderView[], expanded: ReadonlySet<number>): TreeRow[] {
  const rows: TreeRow[] = [];
  // The depth below which everything is hidden, until a folder at that depth or shallower.
  let hiddenBelow = Infinity;
  folders.forEach((folder, index) => {
    if (folder.depth > hiddenBelow) return;
    hiddenBelow = Infinity;
    const next = folders[index + 1];
    const hasFolders = next !== undefined && next.depth > folder.depth;
    const expandable = hasFolders || folder.files.length > 0;
    const open = expandable && expanded.has(index);
    rows.push({ kind: "folder", key: `d${index}`, level: folder.depth + 1, index, folder, expandable, expanded: open });
    if (!open) {
      hiddenBelow = folder.depth;
      return;
    }
    // Sub-folders follow in `folders`; the files of this folder come right after it.
    folder.files.forEach((name, i) => rows.push({ kind: "file", key: `d${index}f${i}`, level: folder.depth + 2, name }));
    if (folder.files_more > 0) rows.push({ kind: "more", key: `d${index}m`, level: folder.depth + 2, count: folder.files_more });
  });
  return rows;
}
