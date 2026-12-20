// SPDX-License-Identifier: GPL-3.0-or-later
// The cleanup detectors of the e2e fake (K-5.7, K-5.8), worked out from the world's files each
// time they are asked for, like the backend's run after every (re)scan: old installers, old
// screenshots, empty files and duplicates. Marks and the kept copy of a group hide candidates.
import type { CandidateView, DuplicateGroupView, Param } from "../../src/bindings";
import type { Item, World } from "./world";

/** Every detector, in the backend's fixed order (`candidates_summary`). */
export const DETECTORS = [
  "duplicate",
  "installer_old",
  "large_old",
  "screenshot_old",
  "download_incomplete",
  "archive_extracted",
  "empty_file",
  "empty_dir",
] as const;

const DAY = 24 * 60 * 60 * 1000;
const ageDays = (item: Item) => Math.floor((Date.now() - item.modified) / DAY);

interface Group {
  id: number;
  content: string;
  copies: Item[];
  keep: Item;
}

/** Duplicates: files with the same content tag. The group keeps the copy the user chose, else the
 * oldest (`keep_rule`). Group IDs follow the tags, so they stay put between calls. */
export function groups(world: World): Group[] {
  const byContent = new Map<string, Item[]>();
  for (const item of world.items) if (item.content) byContent.set(item.content, [...(byContent.get(item.content) ?? []), item]);
  const tags = [...byContent.keys()].sort();
  return tags
    .map((content) => {
      const copies = byContent.get(content)!;
      const chosen = copies.find((c) => c.id === world.keep.get(content));
      const keep = chosen ?? [...copies].sort((a, b) => a.modified - b.modified)[0]!;
      return { id: tags.indexOf(content) + 1, content, copies, keep };
    })
    .filter((g) => g.copies.length > 1);
}

function hidden(world: World, item: Item, detector: string): boolean {
  return world.marks.some(
    (m) =>
      (m.scope === "detector" && m.detector === detector) ||
      (m.scope === "file" && m.itemId === item.id) ||
      (m.scope === "folder" && world.item(m.itemId ?? -1)?.dir === item.dir && world.item(m.itemId ?? -1)?.locationId === item.locationId),
  );
}

export function candidates(world: World): CandidateView[] {
  const { thresholds } = world.settings;
  const found: CandidateView[] = [];
  const add = (item: Item, detector: string, confidence: string, reason: string, params: Record<string, Param>, groupId: number | null = null) => {
    if (hidden(world, item, detector)) return;
    found.push({
      item: world.itemView(item),
      detector,
      confidence,
      reason,
      params,
      reclaim_bytes: item.placeholder ? 0 : item.size,
      group_id: groupId,
    });
  };
  for (const item of world.items) {
    if (item.kind !== "file") continue;
    const age = ageDays(item);
    if (/\.(exe|msi)$/i.test(item.name) && world.os !== "windows" && age >= (thresholds.installer_age_days ?? 30)) {
      add(item, "installer_old", "high", "installer_other_os", { age_days: age, target: "windows" });
    } else if (/\.(dmg|pkg)$/i.test(item.name) && age >= (thresholds.installer_age_days ?? 30)) {
      add(item, "installer_old", "high", "installer_app_installed", { age_days: age });
    }
    if (/^screenshot/i.test(item.name) && age >= (thresholds.screenshot_age_days ?? 30)) {
      add(item, "screenshot_old", "medium", "screenshot_old", { age_days: age });
    }
    if (item.size === 0) add(item, "empty_file", "high", "empty_file", {});
  }
  for (const group of groups(world)) {
    for (const copy of group.copies) {
      if (copy !== group.keep) add(copy, "duplicate", "high", "duplicate_of", { copies: group.copies.length }, group.id);
    }
  }
  return found;
}

export function groupView(world: World, group: Group): DuplicateGroupView {
  const size = group.keep.size;
  return {
    id: group.id,
    size,
    reclaim_bytes: size * (group.copies.length - 1),
    copies: group.copies.map((item) => ({
      item: world.itemView(item),
      keep: item === group.keep,
      in_documents: world.location(item.locationId).kind === "documents",
    })),
  };
}
