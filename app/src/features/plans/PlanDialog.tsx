// SPDX-License-Identifier: GPL-3.0-or-later
import * as Dialog from "@radix-ui/react-dialog";
import { type ReactNode, useId, useState } from "react";
import { FormattedMessage, useIntl } from "react-intl";

import { Modal } from "../../components/Modal";
import { formatBytes, trashName } from "../../i18n/format";
import { currentOs } from "../../shell/platform";
import { summarise } from "./model";
import { planErrorKey, planIssueKey } from "./planErrors";
import type { PlanFlowPhase, Resolution } from "./usePlanFlow";

const BUTTON = "inline-flex h-[34px] items-center gap-2 rounded-md border px-3.5 font-semibold shadow-1";
const PRIMARY = `${BUTTON} border-transparent bg-yolk text-on-yolk hover:bg-yolk-hover disabled:opacity-50`;
const SECONDARY = `${BUTTON} border-border bg-surface hover:bg-surface-2 disabled:opacity-50`;
/** File names listed before "and N more". */
const SHOWN = 12;
const RESOLUTIONS = [
  { value: "keep_both", label: "plan.conflict.keepBoth" },
  { value: "replace", label: "plan.conflict.replace" },
  { value: "skip", label: "plan.conflict.skip" },
] as const satisfies readonly { value: Resolution; label: string }[];

/**
 * The dry-run dialog (DESIGN.md §9 "Review → Apply") for any plan: what changes, what stops it,
 * what was left out, one choice for all conflicts, then progress while it runs. The confirm button
 * repeats the count. Open from "making" to "applying"; the caller reports the result.
 */
export function PlanDialog({
  phase,
  title,
  applyLabel,
  itemName,
  onApply,
  onCancel,
}: {
  phase: PlanFlowPhase;
  title: ReactNode;
  /** The confirm button's text for this many files ("Move 3 files"). */
  applyLabel: (count: number) => ReactNode;
  /** The names of the Items the plan was asked for, for the left-out list. */
  itemName?: (id: number) => string | undefined;
  onApply: (resolution: Resolution | null) => void;
  onCancel: () => void;
}) {
  const intl = useIntl();
  const bodyId = useId();
  const [resolution, setResolution] = useState<Resolution>("keep_both");
  const shownId = phase.kind === "ready" || phase.kind === "applying" ? phase.plan.id : null;
  // A new plan starts from the default choice again.
  const [lastId, setLastId] = useState(shownId);
  if (shownId !== lastId) {
    setLastId(shownId);
    setResolution("keep_both");
  }
  const open = phase.kind === "making" || phase.kind === "ready" || phase.kind === "applying" || phase.kind === "failed";
  const applying = phase.kind === "applying";
  const plan = phase.kind === "ready" || phase.kind === "applying" ? phase.plan : null;
  const summary = plan ? summarise(plan, resolution) : null;
  const confirm = phase.kind === "ready" ? phase.confirm : null;
  const progress = phase.kind === "applying" ? phase.progress : null;
  const trash = trashName(intl, currentOs());

  return (
    <Modal
      open={open}
      // Nothing to cancel once the batch runs: the Executor finishes or rolls back on its own.
      onOpenChange={(next) => !next && !applying && onCancel()}
      width={520}
      aria-describedby={bodyId}
      onEscapeKeyDown={(e) => applying && e.preventDefault()}
    >
      <Dialog.Title className="font-display text-xl font-semibold font-soft">{title}</Dialog.Title>
      <div id={bodyId} className="mt-3 grid gap-3 text-[13px]">
        {phase.kind === "making" && (
          <p role="status" className="text-muted">
            <FormattedMessage id="plan.dialog.making" />
          </p>
        )}
        {phase.kind === "failed" && (
          <p role="alert" className="rounded-md bg-comb-soft px-3 py-2 text-comb">
            <FormattedMessage id={planErrorKey(phase.error.code)} values={phase.error.params} />
          </p>
        )}
        {plan && summary && (
          <>
            <p>
              <FormattedMessage id="plan.dialog.summary" values={{ count: summary.files, size: formatBytes(intl, summary.bytes) }} />
            </p>
            <ul aria-label={intl.formatMessage({ id: "plan.dialog.files" })} className="grid max-h-40 gap-0.5 overflow-auto rounded-md border border-border bg-surface-2 px-3 py-2">
              {plan.operations
                .filter((op) => op.op !== "create_dir")
                .slice(0, SHOWN)
                .map((op) => (
                  <li key={op.index} className="truncate">
                    {op.name}
                    {op.new_name && op.new_name !== op.name && <span className="text-muted"> → {op.new_name}</span>}
                  </li>
                ))}
              {summary.files > SHOWN && (
                <li className="text-muted">
                  <FormattedMessage id="plan.dialog.more" values={{ count: summary.files - SHOWN }} />
                </li>
              )}
            </ul>
            {summary.issues.length > 0 && (
              <ul className="grid gap-1">
                {summary.issues.map((issue) => (
                  <li key={issue.code} className={issue.severity === "blocking" ? "text-comb" : "text-muted"}>
                    <FormattedMessage id={planIssueKey(issue.code)} values={{ count: issue.count, trash }} />
                  </li>
                ))}
              </ul>
            )}
            {summary.conflicts > 0 && (
              <fieldset disabled={applying} className="grid gap-1.5 rounded-md border border-border px-3 py-2">
                <legend className="px-1 font-semibold">
                  <FormattedMessage id="plan.conflict.legend" values={{ count: summary.conflicts }} />
                </legend>
                {RESOLUTIONS.map(({ value, label }) => (
                  <label key={value} className="flex items-center gap-2">
                    <input type="radio" name={`${bodyId}-resolution`} value={value} checked={resolution === value} onChange={() => setResolution(value)} />
                    <FormattedMessage id={label} values={{ trash }} />
                  </label>
                ))}
              </fieldset>
            )}
            {summary.skipped.length > 0 && (
              <details className="rounded-md border border-border px-3 py-2">
                <summary className="cursor-pointer font-semibold">
                  <FormattedMessage id="plan.dialog.leftOut" values={{ count: plan.skipped.length }} />
                </summary>
                <ul className="mt-2 grid gap-2">
                  {summary.skipped.map((group) => (
                    <li key={group.code}>
                      <FormattedMessage id={planErrorKey(group.code)} />
                      {itemName && (
                        <span className="block truncate text-muted">
                          {group.itemIds
                            .map(itemName)
                            .filter((name) => name !== undefined)
                            .join(", ")}
                        </span>
                      )}
                    </li>
                  ))}
                </ul>
              </details>
            )}
            {confirm && (
              <p role="alert" className="rounded-md bg-comb-soft px-3 py-2 text-comb">
                <FormattedMessage id="plan.error.planNeedsConfirmation" values={confirm.params} />
              </p>
            )}
            {applying && (
              <div className="flex items-center gap-3">
                <progress
                  aria-label={intl.formatMessage({ id: "plan.dialog.applying" })}
                  className="h-2 w-48"
                  max={progress?.ops_total ?? 1}
                  value={progress?.ops_done ?? 0}
                />
                <span role="status" aria-live="polite" className="text-muted">
                  {progress ? (
                    <FormattedMessage id="plan.dialog.progress" values={{ done: progress.ops_done ?? 0, total: progress.ops_total ?? 0 }} />
                  ) : (
                    <FormattedMessage id="plan.dialog.applying" />
                  )}
                </span>
              </div>
            )}
          </>
        )}
      </div>
      <div className="mt-5 flex justify-end gap-2">
        <Dialog.Close disabled={applying} className={SECONDARY}>
          <FormattedMessage id={phase.kind === "failed" ? "plan.dialog.close" : "plan.dialog.cancel"} />
        </Dialog.Close>
        {summary && (
          <button
            type="button"
            autoFocus
            disabled={applying || summary.runnable === 0}
            onClick={() => onApply(summary.conflicts > 0 ? resolution : null)}
            className={PRIMARY}
          >
            {confirm ? <FormattedMessage id="plan.dialog.confirm" values={{ count: summary.runnable }} /> : applyLabel(summary.runnable)}
          </button>
        )}
      </div>
    </Modal>
  );
}
