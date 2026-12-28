// SPDX-License-Identifier: GPL-3.0-or-later
import { useCallback, useEffect, useRef, useState } from "react";

import { type BatchProgress, type BatchReportView, type Coded, commands, events, type PlanView } from "../../bindings";
import { unlistenLater } from "../../events";

/** What a plans command answers: the dry run, or a code. */
export type PlanResult = { status: "ok"; data: PlanView } | { status: "error"; error: Coded };

export type PlanFlowPhase =
  | { kind: "idle" }
  /** The backend is making the plan. */
  | { kind: "making" }
  /** The dry run: nothing has changed. `confirm` is set when the plan is bigger than the apply policy allows. */
  | { kind: "ready"; plan: PlanView; confirm: Coded | null }
  | { kind: "applying"; plan: PlanView; progress: BatchProgress | null }
  | { kind: "done"; plan: PlanView; report: BatchReportView }
  | { kind: "failed"; error: Coded };

/** How to settle every conflict of a plan at once (ARCHITECTURE §7: resolutions). */
export type Resolution = "keep_both" | "replace" | "skip";

const UNKNOWN: Coded = { code: "unknown", params: {} };

/**
 * Any plan through the one pipeline (ADR-0002): a planner command makes the plan (the dry run;
 * nothing changes), `plans_apply` runs it with progress, and the report comes back. Only the opaque
 * plan token is held here. A new plan, cancel or unmount discards the open one.
 */
export function usePlanFlow() {
  const [phase, setPhase] = useState<PlanFlowPhase>({ kind: "idle" });
  // Which plan the caller still wants: an answer for an older request is dropped.
  const latest = useRef(0);
  const planId = useRef<string | null>(null);

  const dropPlan = useCallback(() => {
    const id = planId.current;
    planId.current = null;
    if (id) void commands.plansDiscard(id).catch(() => {});
  }, []);

  useEffect(() => dropPlan, [dropPlan]);

  /** Makes a plan with `make`. `null` from `make` means the user backed out (a dialog cancelled). */
  const start = useCallback(
    async (make: () => Promise<PlanResult | null>) => {
      const run = ++latest.current;
      dropPlan();
      setPhase({ kind: "making" });
      let result: PlanResult | null;
      try {
        result = await make();
      } catch {
        result = { status: "error", error: UNKNOWN };
      }
      if (run !== latest.current) {
        if (result?.status === "ok") void commands.plansDiscard(result.data.id).catch(() => {});
        return;
      }
      if (result === null) return setPhase({ kind: "idle" });
      if (result.status === "error") return setPhase({ kind: "failed", error: result.error });
      planId.current = result.data.id;
      setPhase({ kind: "ready", plan: result.data, confirm: null });
    },
    [dropPlan],
  );

  /** Runs the plan shown. `resolution` settles its conflicts; a confirmation shown is consent.
   * `deletePermanently` is the N the user typed in "delete N" (files on a drive without a
   * Trash, or all of them with `insteadOfTrash`). */
  const apply = useCallback(
    async (resolution: Resolution | null, deletePermanently: number | null = null, insteadOfTrash = false) => {
      const id = planId.current;
      if (phase.kind !== "ready" || !id) return;
      const { plan, confirm } = phase;
      const run = latest.current;
      setPhase({ kind: "applying", plan, progress: null });
      const stop = events.batchProgress.listen((e) =>
        setPhase((p) => (p.kind === "applying" ? { ...p, progress: e.payload } : p)),
      );
      let result: Awaited<ReturnType<typeof commands.plansApply>>;
      try {
        result = await commands.plansApply(
          id,
          resolution ? [{ operation: null, resolution }] : [],
          confirm || deletePermanently !== null ? { confirmed: confirm !== null, delete_permanently: deletePermanently, instead_of_trash: insteadOfTrash } : null,
        );
      } catch {
        result = { status: "error", error: UNKNOWN };
      } finally {
        unlistenLater(stop);
      }
      if (run !== latest.current) return;
      if (result.status === "ok") {
        planId.current = null;
        return setPhase({ kind: "done", plan, report: result.data });
      }
      if (result.error.code === "plan_needs_confirmation") {
        return setPhase({ kind: "ready", plan, confirm: result.error });
      }
      planId.current = null;
      setPhase({ kind: "failed", error: result.error });
    },
    [phase],
  );

  /** Drops the plan without running it. */
  const cancel = useCallback(() => {
    latest.current++;
    dropPlan();
    setPhase({ kind: "idle" });
  }, [dropPlan]);

  return { phase, start, apply, cancel };
}
