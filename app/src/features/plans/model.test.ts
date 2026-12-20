// SPDX-License-Identifier: GPL-3.0-or-later
import { describe, expect, it } from "vitest";

import type { PlanView } from "../../bindings";
import { summarise } from "./model";

const plan: PlanView = {
  id: "p",
  kind: "move",
  expires_at: null,
  bytes: 300,
  operations: [
    { index: 0, op: "create_dir", name: "new", size: 0, new_name: "new" },
    { index: 1, op: "move", name: "a.txt", size: 100, new_name: "a.txt" },
    { index: 2, op: "move", name: "b.txt", size: 100, new_name: "b.txt" },
    { index: 3, op: "move", name: "c.txt", size: 100, new_name: "c.txt" },
  ],
  issues: [
    { operation: 1, code: "conflict", severity: "blocking", params: {} },
    { operation: 2, code: "locked", severity: "blocking", params: {} },
    { operation: 3, code: "placeholder", severity: "warning", params: {} },
    { operation: null, code: "sync_root_notice", severity: "info", params: {} },
  ],
  skipped: [
    { item_id: 7, code: "already_there" },
    { item_id: 8, code: "already_there" },
    { item_id: 9, code: "item_missing" },
  ],
};

describe("summarise", () => {
  it("counts files, not the folders made on the way, and leaves out what a blocking issue stops", () => {
    const keep = summarise(plan, "keep_both");
    expect(keep).toMatchObject({ files: 3, bytes: 300, runnable: 2, conflicts: 1 });
    expect(keep.issues.map((i) => [i.code, i.count])).toEqual([
      ["conflict", 1],
      ["locked", 1],
      ["placeholder", 1],
      ["sync_root_notice", 1],
    ]);
    expect(keep.skipped).toEqual([
      { code: "already_there", itemIds: [7, 8] },
      { code: "item_missing", itemIds: [9] },
    ]);
  });

  it("skipping conflicts leaves those operations out too", () => {
    expect(summarise(plan, "skip").runnable).toBe(1);
  });

  it("counts Trash operations on a drive without a Trash apart: kept unless the user consents", () => {
    const op = (index: number, size: number) => ({ index, op: "trash", name: `f${index}`, size, new_name: null });
    const trash: PlanView = {
      ...plan,
      kind: "cleanup",
      operations: [op(0, 100), op(1, 200), op(2, 300), op(3, 400)],
      issues: [
        { operation: 1, code: "no_trash_on_volume", severity: "blocking", params: {} },
        // No Trash and in use: skipped as in use, never deleted for good.
        { operation: 2, code: "no_trash_on_volume", severity: "blocking", params: {} },
        { operation: 2, code: "locked", severity: "blocking", params: {} },
        { operation: 3, code: "placeholder", severity: "warning", params: {} },
      ],
      skipped: [],
    };
    expect(summarise(trash, "keep_both")).toMatchObject({ files: 4, runnable: 2, conflicts: 0, noTrash: 1, noTrashBytes: 200 });
  });
});
