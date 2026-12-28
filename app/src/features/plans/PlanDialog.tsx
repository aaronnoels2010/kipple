// SPDX-License-Identifier: GPL-3.0-or-later
import * as Dialog from "@radix-ui/react-dialog";
import { OctagonAlert } from "lucide-react";
import { type ReactNode, useEffect, useId, useRef, useState } from "react";
import { FormattedMessage, useIntl } from "react-intl";

import type { PlanView } from "../../bindings";
import { Modal } from "../../components/Modal";
import { formatBytes, trashName } from "../../i18n/format";
import { currentOs } from "../../shell/platform";
import { summarise } from "./model";
import { planErrorKey, planIssueKey } from "./planErrors";
import type { PlanFlowPhase, Resolution } from "./usePlanFlow";

const BUTTON = "inline-flex h-[34px] items-center gap-2 rounded-md border px-3.5 font-semibold shadow-1";
const PRIMARY = `${BUTTON} border-transparent bg-yolk text-on-yolk hover:bg-yolk-hover disabled:opacity-50`;
const SECONDARY = `${BUTTON} border-border bg-surface hover:bg-surface-2 disabled:opacity-50`;
const DANGER = `${BUTTON} border-transparent bg-comb text-on-comb hover:bg-comb-hover disabled:opacity-50`;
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
 * repeats the count. Files on a drive without a Trash get a second step first: the typed
 * `delete N` consent, with "Keep files" as the safe default. Open from "making" to "applying"; the
 * caller reports the result.
 */
export function PlanDialog({
  phase,
  title,
  applyLabel,
  itemName,
  details,
  canDelete = false,
  bytes,
  onApply,
  onCancel,
}: {
  phase: PlanFlowPhase;
  title: ReactNode;
  /** The confirm button's text for this many files ("Move 3 files"). */
  applyLabel: (count: number) => ReactNode;
  /** The names of the Items the plan was asked for, for the left-out list. */
  itemName?: (id: number) => string | undefined;
  /** More about the plan, under the summary (cleanup: a line per detector). */
  details?: (plan: PlanView) => ReactNode;
  /** Offers "Delete permanently" beside the Trash. */
  canDelete?: boolean;
  /** What the Items take, when the caller knows better than the plan (a folder with its files). */
  bytes?: number;
  /** `deletePermanently` is the N of a typed `delete N`: those files are deleted for good.
   * `insteadOfTrash`: that is all of them, by the user's choice. */
  onApply: (resolution: Resolution | null, deletePermanently: number | null, insteadOfTrash: boolean) => void;
  onCancel: () => void;
}) {
  const intl = useIntl();
  const bodyId = useId();
  const [resolution, setResolution] = useState<Resolution>("keep_both");
  // The no-Trash step: shown, then what the user chose (`undefined` = not asked yet).
  // "all": the user chose to delete everything for good.
  const [consenting, setConsenting] = useState<false | "no-trash" | "all">(false);
  const [insteadOfTrash, setInsteadOfTrash] = useState(false);
  const [consent, setConsent] = useState<number | null | undefined>(undefined);
  const shownId = phase.kind === "ready" || phase.kind === "applying" ? phase.plan.id : null;
  // A new plan starts from the default choice again.
  const [lastId, setLastId] = useState(shownId);
  if (shownId !== lastId) {
    setLastId(shownId);
    setResolution("keep_both");
    setConsenting(false);
    setInsteadOfTrash(false);
    setConsent(undefined);
  }
  const open = phase.kind === "making" || phase.kind === "ready" || phase.kind === "applying" || phase.kind === "failed";
  const applying = phase.kind === "applying";
  const plan = phase.kind === "ready" || phase.kind === "applying" ? phase.plan : null;
  const summary = plan ? summarise(plan, resolution) : null;
  const confirm = phase.kind === "ready" ? phase.confirm : null;
  const progress = phase.kind === "applying" ? phase.progress : null;
  const trash = trashName(intl, currentOs());
  const choice = summary?.conflicts ? resolution : null;
  const run = (deletePermanently: number | null, instead = false) => {
    setConsent(deletePermanently);
    setInsteadOfTrash(instead);
    setConsenting(false);
    onApply(choice, deletePermanently, instead);
  };
  const all = consenting === "all";
  // The plan has no size for a folder: say none rather than one that is too low.
  const allBytes = bytes ?? (plan?.operations.every((op) => (op.size ?? 0) > 0) ? summary?.bytes : undefined);
  const deletable = summary ? summary.runnable + summary.noTrash : 0;
  const go = () => {
    if (summary && summary.noTrash > 0 && consent === undefined) setConsenting("no-trash");
    else run(consent ?? null, insteadOfTrash);
  };
  // What the confirm button counts: with the consent given, the files deleted for good too.
  const count = insteadOfTrash ? (consent ?? 0) : summary ? summary.runnable + (consent ?? 0) : 0;

  return (
    <Modal
      open={open}
      // Nothing to cancel once the batch runs: the Executor finishes or rolls back on its own.
      onOpenChange={(next) => !next && !applying && onCancel()}
      width={520}
      aria-describedby={bodyId}
      role={consenting ? "alertdialog" : "dialog"}
      onEscapeKeyDown={(e) => applying && e.preventDefault()}
    >
      {consenting && summary ? (
        <Consent
          all={all}
          count={all ? deletable : summary.noTrash}
          bytes={all ? allBytes : summary.noTrashBytes}
          others={all ? 0 : summary.runnable}
          trash={trash}
          bodyId={bodyId}
          onKeep={() => (all ? setConsenting(false) : summary.runnable > 0 ? run(null) : onCancel())}
          onDelete={() => (all ? run(deletable, true) : run(summary.noTrash))}
        />
      ) : (
        <>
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
              <FormattedMessage id="plan.dialog.summary" values={{ count: summary.files, size: formatBytes(intl, bytes ?? summary.bytes) }} />
            </p>
            {details?.(plan)}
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
                {!!consent && (
                  <>
                    {" "}
                    <FormattedMessage id="plan.dialog.confirmDelete" values={{ count: consent, trash }} />
                  </>
                )}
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
      <div className="mt-5 flex flex-wrap justify-end gap-2">
        {canDelete && !confirm && deletable > 0 && (
          <button type="button" disabled={applying} onClick={() => setConsenting("all")} className={`${SECONDARY} me-auto text-comb`}>
            <FormattedMessage id="plan.dialog.deleteInstead" />
          </button>
        )}
        <Dialog.Close disabled={applying} className={SECONDARY}>
          <FormattedMessage id={phase.kind === "failed" ? "plan.dialog.close" : "plan.dialog.cancel"} />
        </Dialog.Close>
        {summary && (
          <button
            type="button"
            autoFocus
            disabled={applying || deletable === 0}
            onClick={go}
            className={confirm && insteadOfTrash ? DANGER : PRIMARY}
          >
            {confirm && insteadOfTrash ? (
              <FormattedMessage id="plan.consent.delete" values={{ count }} />
            ) : confirm ? (
              <FormattedMessage id="plan.dialog.confirm" values={{ count }} />
            ) : count === 0 && summary.noTrash > 0 ? (
              <FormattedMessage id="plan.dialog.next" />
            ) : (
              applyLabel(count)
            )}
          </button>
        )}
      </div>
        </>
      )}
    </Modal>
  );
}

/** The no-Trash consent (DESIGN.md §9): calm words, the count, a typed `delete N` (translated;
 * case and spaces don't matter, the number must be exact), and "Keep files" as the default focus. */
function Consent({
  all,
  count,
  bytes,
  others,
  trash,
  bodyId,
  onKeep,
  onDelete,
}: {
  /** The user chose this; otherwise the drive has no Trash. */
  all: boolean;
  count: number;
  /** `undefined` when it isn't known. */
  bytes?: number;
  /** Files that go to the Trash either way. */
  others: number;
  trash: string;
  bodyId: string;
  onKeep: () => void;
  onDelete: () => void;
}) {
  const intl = useIntl();
  const inputId = useId();
  const keep = useRef<HTMLButtonElement>(null);
  const [typed, setTyped] = useState("");
  // A plain number, so "1,234" or "1.234" isn't part of the phrase.
  const phrase = intl.formatMessage({ id: "plan.consent.phrase" }, { count: String(count) });
  const matches = typed.trim().replace(/\s+/g, " ").toLowerCase() === phrase.toLowerCase();

  useEffect(() => keep.current?.focus(), []);

  return (
    <>
      <header className="flex gap-3">
        <OctagonAlert size={20} strokeWidth={1.9} aria-hidden="true" className="mt-1 shrink-0 text-comb" />
        <div>
          <Dialog.Title className="font-display text-xl font-semibold font-soft">
            <FormattedMessage id={all ? "plan.consent.all.title" : "plan.consent.title"} values={{ count, trash }} />
          </Dialog.Title>
          <p id={bodyId} className="text-muted">
            <FormattedMessage id={all ? "plan.consent.all.body" : "plan.consent.body"} values={{ count, sized: String(bytes !== undefined), size: formatBytes(intl, bytes ?? 0), trash }} />
          </p>
        </div>
      </header>
      <label htmlFor={inputId} className="mt-4 mb-1 block font-semibold">
        <FormattedMessage id="plan.consent.type" values={{ phrase: <span className="font-mono">{phrase}</span> }} />
      </label>
      <input
        id={inputId}
        value={typed}
        onChange={(e) => setTyped(e.target.value)}
        autoComplete="off"
        spellCheck={false}
        placeholder={phrase}
        className="h-[34px] w-full rounded-md border border-border bg-surface px-2 font-mono"
      />
      <p className="mt-2 text-[13px] text-muted">
        <FormattedMessage id={all ? "plan.consent.all.tip" : others > 0 ? "plan.consent.keepOthers" : "plan.consent.tip"} values={{ count: others, trash }} />
      </p>
      <div className="mt-5 flex justify-end gap-2">
        <button ref={keep} type="button" onClick={onKeep} className={SECONDARY}>
          <FormattedMessage id={all ? "plan.consent.all.back" : "plan.consent.keep"} />
        </button>
        <button type="button" disabled={!matches} onClick={onDelete} className={DANGER}>
          <FormattedMessage id="plan.consent.delete" values={{ count }} />
        </button>
      </div>
    </>
  );
}
