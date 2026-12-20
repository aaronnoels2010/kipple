// SPDX-License-Identifier: GPL-3.0-or-later
import type { PlanView } from "../../bindings";
import type { Resolution } from "./usePlanFlow";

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
  issues: IssueGroup[];
  skipped: SkippedGroup[];
}

/** What the dry-run dialog says about a plan, worked out from its operations, issues and skipped items. */
export function summarise(plan: PlanView, resolution: Resolution): PlanSummary {
  const files = plan.operations.filter((op) => op.op !== "create_dir");
  const blocked = new Set<number>();
  const conflicted = new Set<number>();
  const groups = new Map<string, IssueGroup>();
  for (const issue of plan.issues) {
    const group = groups.get(issue.code) ?? { code: issue.code, severity: issue.severity, count: 0 };
    group.count++;
    groups.set(issue.code, group);
    if (issue.operation === null || issue.severity !== "blocking") continue;
    // A conflict is settled by the resolution; anything else blocking leaves the operation out.
    (issue.code === "conflict" ? conflicted : blocked).add(issue.operation);
  }
  const stopped = (index: number) => blocked.has(index) || (resolution === "skip" && conflicted.has(index));
  const skipped = new Map<string, number[]>();
  for (const { code, item_id } of plan.skipped) skipped.set(code, [...(skipped.get(code) ?? []), item_id]);
  return {
    files: files.length,
    bytes: plan.bytes ?? 0,
    runnable: files.filter((op) => !stopped(op.index)).length,
    conflicts: files.filter((op) => conflicted.has(op.index) && !blocked.has(op.index)).length,
    issues: [...groups.values()],
    skipped: [...skipped].map(([code, itemIds]) => ({ code, itemIds })),
  };
}
