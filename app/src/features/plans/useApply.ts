// SPDX-License-Identifier: GPL-3.0-or-later
import { useCallback, useRef, useState } from "react";

import { type BatchProgress, type BatchReportView, commands, type ConsentChoice, events } from "../../bindings";
import { unlistenLater } from "../../events";

export type ApplyOutcome =
  | { kind: "done"; report: BatchReportView }
  /** Bigger than a manual apply may be without a yes: nothing ran, the plan is still open. */
  | { kind: "confirm"; ops: number; bytes: number }
  | { kind: "error"; code: string };

/**
 * Runs `plans_apply` for a stored plan and follows its `BatchProgress`. One apply at a time:
 * a second call while one runs (a double click) does nothing and returns `undefined`.
 */
export function useApply() {
  const [progress, setProgress] = useState<BatchProgress | null>(null);
  const [running, setRunning] = useState(false);
  const busy = useRef(false);

  const apply = useCallback(async (planId: string, consent: ConsentChoice | null): Promise<ApplyOutcome | undefined> => {
    if (busy.current) return undefined;
    busy.current = true;
    setRunning(true);
    setProgress(null);
    const stop = events.batchProgress.listen((e) => setProgress(e.payload));
    try {
      const result = await commands.plansApply(planId, [], consent);
      if (result.status === "ok") return { kind: "done", report: result.data };
      const { code, params } = result.error;
      if (code === "plan_needs_confirmation") {
        return { kind: "confirm", ops: Number(params.ops ?? 0), bytes: Number(params.bytes ?? 0) };
      }
      return { kind: "error", code };
    } catch {
      return { kind: "error", code: "unknown" };
    } finally {
      unlistenLater(stop);
      busy.current = false;
      setRunning(false);
    }
  }, []);

  return { apply, running, progress };
}
