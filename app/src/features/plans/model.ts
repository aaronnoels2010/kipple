// SPDX-License-Identifier: GPL-3.0-or-later
import type { PlanView } from "../../bindings";
import type { Resolution } from "./usePlanFlow";

const NO_TRASH = "no_trash_on_volume";

export interface IssueGroup {
  code: string;
  severity: string;
  /** Operations with this issue. */
  count: number;
}

export interface SkippedGroup {
  code: string;
  itemIds: number[];
}

export interface PlanSummary {
  /** The operations on the user's files (folders the plan creates on the way don't count). */
  files: number;
  bytes: number;
  /** Of those, how many will run: not stopped by a blocking issue, nor by a conflict the user skips. */
  runnable: number;
  /** Operations that land on a name that is taken. */
  conflicts: number;
  /** Trash operations on a drive without a Trash (that is their only blocking issue): kept,
   * unless the user types `delete N` and they are deleted for good (DESIGN.md §9). */
  noTrash: number;
  noTrashBytes: number;
  issues: IssueGroup[];
  skipped: SkippedGroup[];
}

/** What the dry-run dialog says about a plan, worked out from its operations, issues and skipped items. */
export function summarise(plan: PlanView, resolution: Resolution): PlanSummary {
  const files = plan.operations.filter((op) => op.op !== "create_dir");
  const blocking = new Map<number, string[]>();
  const groups = new Map<string, IssueGroup>();
  for (const issue of plan.issues) {
    const group = groups.get(issue.code) ?? { code: issue.code, severity: issue.severity, count: 0 };
    group.count++;
    groups.set(issue.code, group);
    if (issue.operation === null || issue.severity !== "blocking") continue;
    blocking.set(issue.operation, [...(blocking.get(issue.operation) ?? []), issue.code]);
  }
  const codes = (index: number) => blocking.get(index) ?? [];
  // A conflict is settled by the resolution; "no Trash" by the typed consent; anything else
  // blocking leaves the operation out.
  const blocked = (index: number) => codes(index).some((c) => c !== "conflict" && c !== NO_TRASH);
  const conflicted = (index: number) => codes(index).includes("conflict");
  const noTrash = files.filter((op) => op.op === "trash" && codes(op.index).length > 0 && codes(op.index).every((c) => c === NO_TRASH));
  const stopped = (index: number) =>
    blocked(index) || codes(index).includes(NO_TRASH) || (resolution === "skip" && conflicted(index));
  const skipped = new Map<string, number[]>();
  for (const { code, item_id } of plan.skipped) skipped.set(code, [...(skipped.get(code) ?? []), item_id]);
  return {
    files: files.length,
    bytes: plan.bytes ?? 0,
    runnable: files.filter((op) => !stopped(op.index)).length,
    conflicts: files.filter((op) => conflicted(op.index) && !blocked(op.index)).length,
    noTrash: noTrash.length,
    noTrashBytes: noTrash.reduce((sum, op) => sum + (op.size ?? 0), 0),
    issues: [...groups.values()],
    skipped: [...skipped].map(([code, itemIds]) => ({ code, itemIds })),
  };
}
