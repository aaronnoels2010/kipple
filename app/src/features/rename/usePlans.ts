// SPDX-License-Identifier: GPL-3.0-or-later
import { useQueryClient } from "@tanstack/react-query";
import { useCallback, useRef, useState } from "react";

import { type BatchReportView, commands, type StepView } from "../../bindings";
import { useFeedback } from "../feedback/FeedbackProvider";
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
 *
 * A plan whose size differs from the preview's "Rename N" is thrown away unapplied: the files
 * changed since the preview, so what would happen is not what was shown. After an apply, every
 * preview is stale and is fetched again.
 */
export function usePlans() {
  const queryClient = useQueryClient();
  const [busy, setBusy] = useState(false);
  const [report, setReport] = useState<BatchReportView>();
  const [error, setError] = useState<string>();
  const [pending, setPending] = useState<PendingConfirmation>();
  const running = useRef(false);
  const { applied } = useFeedback();

  const apply = useCallback(async (planId: string, confirmed: boolean) => {
    const result = await commands.plansApply(planId, [], confirmed ? { confirmed: true, delete_permanently: null } : null);
    if (result.status === "ok") {
      applied(result.data, "rename");
      setReport(result.data);
      return void queryClient.invalidateQueries({ queryKey: ["rename-preview"] });
    }
    const { code, params } = result.error;
    if (code === "plan_needs_confirmation") {
      return setPending({ planId, ops: Number(params.ops ?? 0), bytes: Number(params.bytes ?? 0) });
    }
    setError(code);
  }, [queryClient, applied]);

  /** Plans and applies `steps` over `itemIds`; `expected` is the preview's "Rename N". */
  const rename = useCallback(
    async (itemIds: number[], steps: StepView[], expected: number) => {
      if (running.current) return;
      running.current = true;
      setBusy(true);
      setError(undefined);
      setReport(undefined);
      try {
        const plan = await commands.plansRename(itemIds, steps, utcOffsetMinutes());
        if (plan.status === "error") return setError(plan.error.code);
        if (plan.data.operations.length !== expected) {
          setError("rename_preview_stale");
          return void commands.plansDiscard(plan.data.id).catch(() => {});
        }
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
    if (!request || running.current) return;
    running.current = true;
    setBusy(true);
    try {
      await apply(request.planId, true);
    } catch {
      setError("unknown");
    } finally {
      running.current = false;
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
