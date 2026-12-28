// SPDX-License-Identifier: GPL-3.0-or-later
import { useQueryClient } from "@tanstack/react-query";
import { CircleCheck, OctagonAlert, X } from "lucide-react";
import { createContext, type ReactNode, useCallback, useContext, useEffect, useMemo, useRef, useState } from "react";
import { FormattedMessage, useIntl } from "react-intl";

import { type BatchReportView, commands, type UndoReportView, type UndoSkipView } from "../../bindings";
import { trashName } from "../../i18n/format";
import { currentOs, hasModifier } from "../../shell/platform";
import { planErrorKey } from "../plans/planErrors";
import { useApply } from "../plans/useApply";
import { SkippedDialog } from "./SkippedDialog";

/** What the toast says. */
type ToastState =
  | { kind: "applied"; report: BatchReportView; source: string; folder: string }
  | { kind: "undone"; view: UndoReportView }
  | { kind: "error"; id: string };

export interface Feedback {
  /** After a batch ran (apply, Resume, Retry): the toast with Undo, and the skipped-files
   * banner when something was left out. What was deleted for good is said apart, without Undo.
   * `source` is the plan kind (`cleanup`, `rename`…), `folder` the name of where a move went. */
  applied: (report: BatchReportView, source: string, folder?: string) => void;
  /** Undoes a batch, or some of its operations, and says how it went. */
  undo: (batchId: number, operations?: number[]) => Promise<UndoReportView | undefined>;
  /** Says how an Undo or rollback that ran elsewhere went (the recovery banner). */
  undone: (view: UndoReportView) => void;
  /** An error toast with this locale message. */
  failed: (messageId: string) => void;
  /** Opens the list of what a batch skipped, with Retry. */
  showSkipped: (batchId: number) => void;
  /** A plan of what a batch skipped for a reason that can pass, applied at once. */
  retry: (batchId: number) => Promise<void>;
  /** The batch the skipped-files banner is about, if any. */
  skipped: BatchReportView | null;
  dismissSkipped: () => void;
  /** An Undo or Retry is running. */
  busy: boolean;
}

const NOOP: Feedback = {
  applied: () => {},
  undo: async () => undefined,
  undone: () => {},
  failed: () => {},
  showSkipped: () => {},
  retry: async () => {},
  skipped: null,
  dismissSkipped: () => {},
  busy: false,
};

const FeedbackContext = createContext<Feedback>(NOOP);

/** The feedback after every change (DESIGN.md §9): screens report a finished batch here. */
export const useFeedback = () => useContext(FeedbackContext);

/** How long a toast stays when the pointer and focus are elsewhere. */
export const TOAST_MS = 8000;

/** What a batch did that Undo can take back: not what it deleted for good. */
const undoable = (r: BatchReportView) => (r.done ?? 0) - (r.deleted ?? 0);

const leftOut = (r: BatchReportView) => (r.skipped ?? 0) + (r.failed ?? 0) + (r.unknown ?? 0);

function isTyping(target: EventTarget | null): boolean {
  return target instanceof HTMLElement && (target.isContentEditable || ["INPUT", "TEXTAREA", "SELECT"].includes(target.tagName));
}

export function FeedbackProvider({ children }: { children: ReactNode }) {
  const client = useQueryClient();
  const [toast, setToast] = useState<ToastState | null>(null);
  const [skipped, setSkipped] = useState<BatchReportView | null>(null);
  const [skippedOpen, setSkippedOpen] = useState<number | null>(null);
  const [undoSkips, setUndoSkips] = useState<UndoSkipView[] | null>(null);
  const [undoing, setUndoing] = useState(false);
  const undoRunning = useRef(false);
  // The last batch this session ran: what ⌘/Ctrl Z undoes.
  const last = useRef<number | null>(null);
  const { apply, running: retrying } = useApply();

  const refresh = useCallback(() => {
    void client.invalidateQueries({ queryKey: ["history"] });
    void client.invalidateQueries({ queryKey: ["recovery"] });
    // Overview's space saved, files tidied and Trash reminder (K-5.9).
    void client.invalidateQueries({ queryKey: ["stats"] });
  }, [client]);

  const applied = useCallback(
    (report: BatchReportView, source: string, folder = "") => {
      if (report.batch_id !== null) last.current = undoable(report) > 0 ? report.batch_id : null;
      setToast({ kind: "applied", report, source, folder });
      setSkipped(leftOut(report) > 0 ? report : null);
      refresh();
    },
    [refresh],
  );

  const undone = useCallback(
    (view: UndoReportView) => {
      setToast({ kind: "undone", view });
      refresh();
    },
    [refresh],
  );

  const failed = useCallback((id: string) => setToast({ kind: "error", id }), []);

  const undo = useCallback(
    async (batchId: number, operations?: number[]) => {
      if (undoRunning.current) return undefined;
      undoRunning.current = true;
      setUndoing(true);
      try {
        const result = await commands.historyUndo(batchId, operations ?? null);
        if (result.status === "error") {
          failed(undoErrorKey(result.error.code));
          return undefined;
        }
        if (last.current === batchId) last.current = null;
        setSkipped((s) => (s?.batch_id === batchId ? null : s));
        undone(result.data);
        return result.data;
      } catch {
        failed("undo.error.unknown");
        return undefined;
      } finally {
        undoRunning.current = false;
        setUndoing(false);
        refresh();
      }
    },
    [failed, undone, refresh],
  );

  const retry = useCallback(
    async (batchId: number) => {
      const plan = await commands.plansRetry(batchId).catch(() => null);
      if (!plan) return failed("plan.error.unknown");
      if (plan.status === "error") {
        return failed(plan.error.code === "plan_empty" ? "skipped.nothingToRetry" : planErrorKey(plan.error.code));
      }
      setSkippedOpen(null);
      // The user already chose these files once: a big retry needs no second yes.
      let outcome = await apply(plan.data.id, null);
      if (outcome?.kind === "confirm") outcome = await apply(plan.data.id, { confirmed: true, delete_permanently: null });
      if (outcome?.kind === "done") applied(outcome.report, "retry");
      else if (outcome?.kind === "error") failed(planErrorKey(outcome.code));
    },
    [apply, applied, failed],
  );

  // ⌘/Ctrl Z undoes the last batch of this session (DESIGN.md §9), outside text fields.
  useEffect(() => {
    function onKeyDown(e: KeyboardEvent) {
      if (e.repeat || !hasModifier(e) || e.shiftKey || e.altKey || e.key.toLowerCase() !== "z") return;
      if (isTyping(e.target) || last.current === null || document.querySelector("[role=dialog],[role=alertdialog]")) return;
      e.preventDefault();
      void undo(last.current);
    }
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [undo]);

  const value = useMemo<Feedback>(
    () => ({
      applied,
      undo,
      undone,
      failed,
      showSkipped: setSkippedOpen,
      retry,
      skipped,
      dismissSkipped: () => setSkipped(null),
      busy: undoing || retrying,
    }),
    [applied, undo, undone, failed, retry, skipped, undoing, retrying],
  );

  return (
    <FeedbackContext.Provider value={value}>
      {children}
      <Toast toast={toast} onDismiss={() => setToast(null)} onShowUndoSkips={setUndoSkips} />
      <SkippedDialog
        batchId={skippedOpen}
        undoSkips={undoSkips}
        onClose={() => {
          setSkippedOpen(null);
          setUndoSkips(null);
        }}
      />
    </FeedbackContext.Provider>
  );
}

export function undoErrorKey(code: string): string {
  if (code === "batch_not_undoable") return "undo.error.notUndoable";
  if (code === "undo_nothing_picked") return "undo.error.nothingPicked";
  return code.startsWith("plan_") || code.startsWith("state_") ? planErrorKey(code) : "undo.error.unknown";
}

/** The toast: inverted, bottom centre, in a polite live region that is always there, so a
 * screen reader hears each new message (DESIGN.md §8). It leaves after [`TOAST_MS`], but not
 * while the pointer or the focus is on it. */
function Toast({
  toast,
  onDismiss,
  onShowUndoSkips,
}: {
  toast: ToastState | null;
  onDismiss: () => void;
  onShowUndoSkips: (skips: UndoSkipView[]) => void;
}) {
  const intl = useIntl();
  const feedback = useFeedback();
  const [held, setHeld] = useState(false);

  useEffect(() => {
    if (!toast || held) return;
    const timer = setTimeout(onDismiss, TOAST_MS);
    return () => clearTimeout(timer);
  }, [toast, held, onDismiss]);

  let body: ReactNode = null;
  if (toast?.kind === "applied") {
    const { report, source, folder } = toast;
    const left = leftOut(report);
    body = (
      <>
        <CircleCheck size={18} strokeWidth={1.9} aria-hidden="true" className="shrink-0 text-inverse-ok" />
        <span>
          {!!report.deleted && <FormattedMessage id="toast.deleted" values={{ count: report.deleted }} />}
          {!!report.deleted && undoable(report) > 0 && " "}
          {(!report.deleted || undoable(report) > 0) && (
            <FormattedMessage id="toast.applied" values={{ source, folder, count: undoable(report), trash: trashName(intl, currentOs()) }} />
          )}
          {left > 0 && (
            <>
              {" "}
              <FormattedMessage id="toast.leftOut" values={{ count: left }} />
            </>
          )}
        </span>
        {undoable(report) > 0 && report.batch_id !== null && (
          <ToastButton disabled={feedback.busy} onClick={() => void feedback.undo(report.batch_id!).then(() => undefined)}>
            <FormattedMessage id="toast.undo" />
          </ToastButton>
        )}
        {left > 0 && report.batch_id !== null && (
          <ToastButton onClick={() => feedback.showSkipped(report.batch_id!)}>
            <FormattedMessage id="skipped.show" />
          </ToastButton>
        )}
      </>
    );
  } else if (toast?.kind === "undone") {
    const { view } = toast;
    body = (
      <>
        <CircleCheck size={18} strokeWidth={1.9} aria-hidden="true" className="shrink-0 text-inverse-ok" />
        <span>
          <FormattedMessage id="toast.undone" values={{ count: view.report.done ?? 0 }} />
          {view.skipped.length > 0 && (
            <>
              {" "}
              <FormattedMessage id="toast.undoSkipped" values={{ count: view.skipped.length }} />
            </>
          )}
          {(view.changed ?? 0) > 0 && (
            <>
              {" "}
              <FormattedMessage id="toast.undoChanged" values={{ count: view.changed ?? 0 }} />
            </>
          )}
        </span>
        {view.skipped.length > 0 && (
          <ToastButton onClick={() => onShowUndoSkips(view.skipped)}>
            <FormattedMessage id="skipped.show" />
          </ToastButton>
        )}
      </>
    );
  } else if (toast?.kind === "error") {
    body = (
      <>
        <OctagonAlert size={18} strokeWidth={1.9} aria-hidden="true" className="shrink-0 text-inverse-accent" />
        <span>
          <FormattedMessage id={toast.id} />
        </span>
      </>
    );
  }

  return (
    <div
      role="status"
      aria-live="polite"
      className="pointer-events-none fixed inset-x-0 bottom-5 z-50 flex justify-center px-4"
      onMouseEnter={() => setHeld(true)}
      onMouseLeave={() => setHeld(false)}
      onFocus={() => setHeld(true)}
      onBlur={() => setHeld(false)}
    >
      {toast && (
        <div className="pointer-events-auto inline-flex max-w-full items-center gap-3 rounded-[14px] bg-text py-2.5 ps-[14px] pe-2.5 font-medium text-bg shadow-3">
          {body}
          <button
            type="button"
            onClick={onDismiss}
            aria-label={intl.formatMessage({ id: "toast.dismiss" })}
            className="grid h-[28px] w-[28px] place-items-center rounded-md opacity-60 hover:bg-bg/15 hover:opacity-100"
          >
            <X size={16} strokeWidth={1.9} aria-hidden="true" />
          </button>
        </div>
      )}
    </div>
  );
}

function ToastButton({ onClick, disabled, children }: { onClick: () => void; disabled?: boolean; children: ReactNode }) {
  return (
    <button
      type="button"
      onClick={onClick}
      disabled={disabled}
      className="h-[28px] shrink-0 rounded-md px-2 font-semibold text-inverse-accent hover:bg-bg/15 disabled:opacity-50"
    >
      {children}
    </button>
  );
}
