// SPDX-License-Identifier: GPL-3.0-or-later
// The icon and colours of a batch, by its source (History and Overview's recent History).
import { FolderInput, FolderTree, type LucideIcon, PencilLine, RotateCcw, Trash2, Undo2, Workflow } from "lucide-react";

export const BATCH_ICONS: Record<string, { icon: LucideIcon; color: string }> = {
  cleanup: { icon: Trash2, color: "text-comb bg-comb-soft" },
  manual: { icon: Trash2, color: "text-comb bg-comb-soft" },
  rename: { icon: PencilLine, color: "text-sky bg-sky-soft" },
  tidy: { icon: FolderTree, color: "text-sage bg-sage-soft" },
  move: { icon: FolderInput, color: "text-yolk-ink bg-yolk-soft" },
  rule: { icon: Workflow, color: "text-yolk-ink bg-yolk-soft" },
  undo: { icon: Undo2, color: "text-muted bg-surface-2" },
  retry: { icon: RotateCcw, color: "text-muted bg-surface-2" },
};

/** The icon of a batch's source (an Undo's for one Kipple doesn't know). */
export function batchIcon(source: string) {
  return BATCH_ICONS[source] ?? BATCH_ICONS.undo!;
}
