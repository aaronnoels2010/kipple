// SPDX-License-Identifier: GPL-3.0-or-later
import { useCallback, useEffect, useRef, useState } from "react";
import { useIntl } from "react-intl";

import { type BatchProgress, type BatchReportView, type Coded, commands, events, type TidyPreview } from "../../bindings";
import { unlistenLater } from "../../events";
import { useFeedback } from "../feedback/FeedbackProvider";
import { planErrorKey } from "../plans/planErrors";
import { categoryFolders, type PresetInfo } from "./model";

export type TidyPhase =
  | { kind: "idle" }
  | { kind: "previewing" }
  /** The dry run: nothing has moved. `confirm` is set when the plan is bigger than the policy allows. */
  | { kind: "ready"; preview: TidyPreview; confirm: Coded | null }
  | { kind: "applying"; preview: TidyPreview; progress: BatchProgress | null }
  | { kind: "done"; report: BatchReportView }
  | { kind: "failed"; error: { id: string; values: Record<string, string | number | boolean | null> } };

/** The locale message for a failure code of `plans_tidy` or `plans_apply`. */
export function tidyError(error: Coded): { id: string; values: Record<string, string | number | boolean | null> } {
  const values = error.params;
  if (error.code === "item_offline") return { id: "tidy.error.offline", values };
  if (error.code.startsWith("plan_") || error.code.startsWith("resolution_") || error.code.startsWith("state_")) {
    return { id: planErrorKey(error.code), values };
  }
  return { id: "tidy.error.failed", values };
}

/** The Tidy screen's flow: a preset and a Location give a dry run (the plan is stored, nothing
 * moves); apply runs that plan; any new dry run, discard or leaving the screen drops the old plan. */
export function useTidy() {
  const intl = useIntl();
  const [phase, setPhase] = useState<TidyPhase>({ kind: "idle" });
  // Which dry run the screen still wants: an answer for an older one is dropped.
  const latest = useRef(0);
  const planId = useRef<string | null>(null);
  const { applied } = useFeedback();

  const dropPlan = useCallback(() => {
    const id = planId.current;
    planId.current = null;
    if (id) void commands.plansDiscard(id).catch(() => {});
  }, []);

  useEffect(() => dropPlan, [dropPlan]);

  const preview = useCallback(
    async (preset: PresetInfo["id"], locationId: number) => {
      const run = ++latest.current;
      dropPlan();
      setPhase({ kind: "previewing" });
      const result = await commands.plansTidy(locationId, preset, categoryFolders(intl), -new Date().getTimezoneOffset());
      if (run !== latest.current) {
        if (result.status === "ok" && result.data.plan) void commands.plansDiscard(result.data.plan.id).catch(() => {});
        return;
      }
      if (result.status === "error") return setPhase({ kind: "failed", error: tidyError(result.error) });
      planId.current = result.data.plan?.id ?? null;
      setPhase({ kind: "ready", preview: result.data, confirm: null });
    },
    [dropPlan, intl],
  );

  const discard = useCallback(() => {
    latest.current++;
    dropPlan();
    setPhase({ kind: "idle" });
  }, [dropPlan]);

  const apply = useCallback(
    async (confirmed: boolean) => {
      const id = planId.current;
      if (phase.kind !== "ready" || !phase.preview.plan || !id) return;
      const shown = phase.preview;
      setPhase({ kind: "applying", preview: shown, progress: null });
      const stop = events.batchProgress.listen((e) =>
        setPhase((p) => (p.kind === "applying" ? { ...p, progress: e.payload } : p)),
      );
      const result = await commands.plansApply(id, [], confirmed ? { confirmed: true, delete_permanently: null } : null);
      unlistenLater(stop);
      if (result.status === "ok") {
        planId.current = null;
        applied(result.data, "tidy");
        return setPhase({ kind: "done", report: result.data });
      }
      if (result.error.code === "plan_needs_confirmation") {
        return setPhase({ kind: "ready", preview: shown, confirm: result.error });
      }
      planId.current = null;
      setPhase({ kind: "failed", error: tidyError(result.error) });
    },
    [phase, applied],
  );

  return { phase, preview, discard, apply };
}
