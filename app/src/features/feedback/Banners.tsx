// SPDX-License-Identifier: GPL-3.0-or-later
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { LifeBuoy, TriangleAlert } from "lucide-react";
import { Fragment, useState } from "react";
import { FormattedMessage, useIntl } from "react-intl";

import { commands, type HistoryBatch } from "../../bindings";
import { Banner, BUTTON_SM, BUTTON_SM_PRIMARY } from "../../components/Banner";
import { trashName } from "../../i18n/format";
import { currentOs } from "../../shell/platform";
import { applyErrorKey } from "../plans/codes";
import { planErrorKey } from "../plans/planErrors";
import { useFeedback } from "./FeedbackProvider";

/** The skipped-files banner after a batch that left files out (DESIGN.md §9): counts by
 * reason, Show files and Retry. */
export function SkippedBanner() {
  const { skipped: report, showSkipped, retry, dismissSkipped, busy } = useFeedback();
  if (!report || report.batch_id === null) return null;
  const batchId = report.batch_id;
  const count = (report.skipped ?? 0) + (report.failed ?? 0) + (report.unknown ?? 0);
  return (
    <Banner
      kind="danger"
      icon={TriangleAlert}
      title={<FormattedMessage id="skipped.banner" values={{ count }} />}
      actions={
        <>
          <button type="button" onClick={() => showSkipped(batchId)} className={BUTTON_SM}>
            <FormattedMessage id="skipped.show" />
          </button>
          <button type="button" disabled={busy} onClick={() => void retry(batchId)} className={BUTTON_SM}>
            <FormattedMessage id="skipped.retry" />
          </button>
          <button type="button" onClick={dismissSkipped} className={BUTTON_SM}>
            <FormattedMessage id="banner.dismiss" />
          </button>
        </>
      }
    >
      {report.errors.map((e, i) => (
        <Fragment key={e.code}>
          {i > 0 && " · "}
          <FormattedMessage id="skipped.reason" values={{ count: e.count ?? 0, reason: <FormattedMessage id={applyErrorKey(e.code)} /> }} />
        </Fragment>
      ))}
    </Banner>
  );
}

const DISMISSED_KEY = "kipple.recovery.dismissed";

function readDismissed(): number[] {
  try {
    const value: unknown = JSON.parse(localStorage.getItem(DISMISSED_KEY) ?? "[]");
    return Array.isArray(value) ? value.filter((v): v is number => typeof v === "number") : [];
  } catch {
    return [];
  }
}

/** Errors of Resume and Roll back, as locale keys. */
function recoveryErrorKey(code: string): string {
  if (code === "plan_expired" || code === "plan_not_found") return "recovery.error.expired";
  if (code === "batch_not_resumable") return "recovery.error.notResumable";
  return code.startsWith("plan_") || code.startsWith("state_") ? planErrorKey(code) : "recovery.error.unknown";
}

/** Resume and Roll back of an interrupted batch, for the banner and History. */
export function useRecovery() {
  const client = useQueryClient();
  const feedback = useFeedback();
  const [working, setWorking] = useState(false);

  const run = async (batch: HistoryBatch, resume: boolean) => {
    if (batch.id === null || working) return;
    setWorking(true);
    try {
      if (resume) {
        const result = await commands.recoveryResume(batch.id);
        if (result.status === "ok") feedback.applied(result.data, batch.source);
        else feedback.failed(recoveryErrorKey(result.error.code));
      } else {
        const result = await commands.recoveryRollback(batch.id);
        if (result.status === "ok") feedback.undone(result.data);
        else feedback.failed(recoveryErrorKey(result.error.code));
      }
    } catch {
      feedback.failed("recovery.error.unknown");
    } finally {
      setWorking(false);
      void client.invalidateQueries({ queryKey: ["recovery"] });
      void client.invalidateQueries({ queryKey: ["history"] });
      void client.invalidateQueries({ queryKey: ["stats"] });
    }
  };

  return { working, resume: (b: HistoryBatch) => run(b, true), rollBack: (b: HistoryBatch) => run(b, false) };
}

/**
 * The recovery banner (K-4.7, DESIGN.md §9): a batch a crash interrupted, settled at startup.
 * Resume runs what didn't start; Roll back puts back what did. Dismiss hides it here; the batch
 * stays in History with the same buttons.
 */
export function RecoveryBanner() {
  const [dismissed, setDismissed] = useState(readDismissed);
  const recovery = useRecovery();
  const list = useQuery({
    queryKey: ["recovery"],
    queryFn: async () => {
      const result = await commands.recoveryList();
      if (result.status === "error") throw new Error(result.error.code);
      return result.data;
    },
  });
  const open = (list.data ?? []).filter((b) => b.id !== null && !dismissed.includes(b.id));
  const batch = open[0];
  if (!batch || batch.id === null) return null;
  const id = batch.id;

  const dismiss = () => {
    const next = [...dismissed, id];
    setDismissed(next);
    try {
      localStorage.setItem(DISMISSED_KEY, JSON.stringify(next));
    } catch {
      // Not stored: it shows again next time, which is safe.
    }
  };

  return (
    <RecoveryView
      batch={batch}
      more={open.length - 1}
      working={recovery.working}
      onResume={() => void recovery.resume(batch)}
      onRollBack={() => void recovery.rollBack(batch)}
      onDismiss={dismiss}
    />
  );
}

export function RecoveryView({
  batch,
  more,
  working,
  onResume,
  onRollBack,
  onDismiss,
}: {
  batch: HistoryBatch;
  more: number;
  working: boolean;
  onResume: () => void;
  onRollBack: () => void;
  onDismiss: () => void;
}) {
  const intl = useIntl();
  // An interrupted Undo isn't resumed: running the Undo again from History finishes it.
  const isUndo = batch.source === "undo";
  return (
    <Banner
      kind="recovery"
      icon={LifeBuoy}
      role="region"
      title={<FormattedMessage id="recovery.title" values={{ source: batch.source, count: batch.op_count ?? 0, trash: trashName(intl, currentOs()) }} />}
      actions={
        <>
          {!isUndo && (
            <button type="button" disabled={working} onClick={onResume} className={BUTTON_SM_PRIMARY}>
              <FormattedMessage id="recovery.resume" />
            </button>
          )}
          {!isUndo && (
            <button type="button" disabled={working} onClick={onRollBack} className={BUTTON_SM}>
              <FormattedMessage id="recovery.rollBack" />
            </button>
          )}
          <button type="button" disabled={working} onClick={onDismiss} className={BUTTON_SM}>
            <FormattedMessage id="banner.dismiss" />
          </button>
        </>
      }
    >
      <FormattedMessage id="recovery.body" values={{ done: batch.done ?? 0, pending: batch.pending ?? 0 }} />{" "}
      {isUndo && (
        <>
          <FormattedMessage id="recovery.undoAgain" />{" "}
        </>
      )}
      {/* "Nothing was lost" only when every operation is accounted for. */}
      {(batch.unknown ?? 0) > 0 ? (
        <FormattedMessage id="recovery.unknown" values={{ count: batch.unknown ?? 0 }} />
      ) : (
        <FormattedMessage id="recovery.safe" />
      )}
      {more > 0 && (
        <>
          {" "}
          <FormattedMessage id="recovery.more" values={{ count: more }} />
        </>
      )}
    </Banner>
  );
}
