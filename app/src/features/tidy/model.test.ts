// SPDX-License-Identifier: GPL-3.0-or-later
import { describe, expect, it } from "vitest";

import type { TidyFolderView } from "../../bindings";
import { catalogs } from "../../i18n/catalog";
import { CATEGORY_FOLDER_KEYS, SKIP_KEYS, visibleRows } from "./model";

const folder = (depth: number, name: string, files: string[] = [], files_more = 0): TidyFolderView => ({
  depth,
  name,
  is_new: true,
  total: files.length,
  files,
  files_more,
});

describe("visibleRows", () => {
  const tree = [folder(0, "2025"), folder(1, "11", ["a.zip", "b.zip"], 3), folder(0, "2026", ["c.zip"])];

  it("shows closed folders only, and what is under an open one", () => {
    const keys = (open: number[]) => visibleRows(tree, new Set(open)).map((r) => `${r.kind}:${r.level}`);
    expect(keys([])).toEqual(["folder:1", "folder:1"]);
    expect(keys([0])).toEqual(["folder:1", "folder:2", "folder:1"]);
    expect(keys([0, 1])).toEqual(["folder:1", "folder:2", "file:3", "file:3", "more:3", "folder:1"]);
    // An open folder whose parent is closed stays hidden.
    expect(keys([1])).toEqual(["folder:1", "folder:1"]);
  });

  it("marks a folder with nothing inside as not expandable", () => {
    const [row] = visibleRows([folder(0, "Empty")], new Set([0]));
    expect(row).toMatchObject({ kind: "folder", expandable: false, expanded: false });
  });
});

describe("tidy messages", () => {
  it.each(Object.entries(catalogs))("%s has a folder name for every type category and a text for every skip code", (_, messages) => {
    for (const key of [...Object.values(CATEGORY_FOLDER_KEYS), ...Object.values(SKIP_KEYS)]) expect(messages[key], key).toBeTruthy();
  });
});
