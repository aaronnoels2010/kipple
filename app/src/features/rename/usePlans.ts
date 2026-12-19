// SPDX-License-Identifier: GPL-3.0-or-later
import { useCallback, useRef, useState } from "react";

import { type BatchReportView, commands, type StepView } from "../../bindings";
import { utcOffsetMinutes } from "./model";

export interface PendingConfirmation {
  planId: string;
  ops: number;
  bytes: number;
}

/**
 * The boundary between the rename screens and the plan store (K-4.4): `plans_rename` makes the plan
 * from the same steps the preview showed, `plans_apply` runs it. The UI holds only the opaque plan
 * token. A plan bigger than the apply policy allows comes back as a confirmation request; the
 * dialog shows it and confirming sends the consent.
 */
export function usePlans() {
  const [busy, setBusy] = useState(false);
  const [report, setReport] = useState<BatchReportView>();
  const [error, setError] = useState<string>();
  const [pending, setPending] = useState<PendingConfirmation>();
  const running = useRef(false);

  const apply = useCallback(async (planId: string, confirmed: boolean) => {
    const result = await commands.plansApply(planId, [], confirmed ? { confirmed: true, delete_permanently: null } : null);
    if (result.status === "ok") return setReport(result.data);
    const { code, params } = result.error;
    if (code === "plan_needs_confirmation") {
      return setPending({ planId, ops: Number(params.ops ?? 0), bytes: Number(params.bytes ?? 0) });
    }
    setError(code);
  }, []);

  const rename = useCallback(
    async (itemIds: number[], steps: StepView[]) => {
      if (running.current) return;
      running.current = true;
      setBusy(true);
      setError(undefined);
      setReport(undefined);
      try {
        const plan = await commands.plansRename(itemIds, steps, utcOffsetMinutes());
        if (plan.status === "error") return setError(plan.error.code);
        await apply(plan.data.id, false);
      } catch {
        setError("unknown");
      } finally {
        running.current = false;
        setBusy(false);
      }
    },
    [apply],
  );

  const confirm = useCallback(async () => {
    const request = pending;
    setPending(undefined);
    if (!request) return;
    setBusy(true);
    try {
      await apply(request.planId, true);
    } catch {
      setError("unknown");
    } finally {
      setBusy(false);
    }
  }, [pending, apply]);

  const cancel = useCallback(() => {
    const request = pending;
    setPending(undefined);
    if (request) void commands.plansDiscard(request.planId).catch(() => {});
  }, [pending]);

  const reset = useCallback(() => {
    setReport(undefined);
    setError(undefined);
  }, []);

  return { busy, report, error, pending, rename, confirm, cancel, reset };
}
