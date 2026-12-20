// SPDX-License-Identifier: GPL-3.0-or-later
// Item IDs travel in a drag as their own data type: never a path, and a drop from outside the app
// (a file from the desktop) doesn't carry it, so it is ignored.

export const DRAG_TYPE = "application/x-kipple-items";
/** More than this in one drag is not something the UI ever sends. */
const MAX_DRAGGED = 100_000;

export function setDraggedItems(data: DataTransfer, ids: number[]): void {
  data.setData(DRAG_TYPE, JSON.stringify(ids));
  data.effectAllowed = "move";
}

/** Whether a drag carries Items (readable during dragover, when the data itself is not). */
export const carriesItems = (data: DataTransfer | null): boolean => Array.from(data?.types ?? []).includes(DRAG_TYPE);

/** The Item IDs of a drop, or none if the data isn't a list of IDs. */
export function draggedItems(data: DataTransfer | null): number[] {
  try {
    const ids: unknown = JSON.parse(data?.getData(DRAG_TYPE) || "[]");
    if (!Array.isArray(ids) || ids.length > MAX_DRAGGED) return [];
    return ids.every((id) => Number.isSafeInteger(id) && id >= 0) ? (ids as number[]) : [];
  } catch {
    return [];
  }
}
