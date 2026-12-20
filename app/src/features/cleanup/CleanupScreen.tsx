// SPDX-License-Identifier: GPL-3.0-or-later
import * as Dialog from "@radix-ui/react-dialog";
import { useVirtualizer } from "@tanstack/react-virtual";
import { Check, Cloud, ExternalLink, EyeOff, Layers, Pin, RefreshCw, Trash2, X } from "lucide-react";
import { type KeyboardEvent, type RefObject, useCallback, useEffect, useId, useMemo, useRef, useState } from "react";
import { FormattedMessage, useIntl } from "react-intl";

import { type CandidateView, type Coded, commands, type MarkScope } from "../../bindings";
import { ConfidenceEggs } from "../../components/ConfidenceEggs";
import { EmptyState } from "../../components/EmptyState";
import { IconButton } from "../../components/IconButton";
import { Kbd } from "../../components/Kbd";
import { formatBytes, formatFiles, trashName } from "../../i18n/format";
import { currentOs, hasModifier, shortcutLabel } from "../../shell/platform";
import { isTyping } from "../../shell/useShortcuts";
import { MetadataPanel } from "../browse/MetadataPanel";
import { useItemDetail } from "../browse/useItemDetail";
import { useOpenItem } from "../browse/useOpenItem";
import { moveSelection } from "../browse/useListNavigation";
import { PlanDialog } from "../plans/PlanDialog";
import { useFeedback } from "../feedback/FeedbackProvider";
import { usePlanFlow } from "../plans/usePlanFlow";
import { DuplicateResolver } from "./DuplicateResolver";
import {
  cleanupErrorKey,
  confidenceOf,
  DETECTORS,
  detectorInfo,
  perDetector,
  reasonKey,
  reasonValues,
  type Selection,
  selectionBytes,
  trashable,
} from "./model";
import { TrashReminder } from "./TrashReminder";
import { useAnalysis, useCandidates, useCandidateSummary, useRefreshCandidates } from "./useCleanup";

const ROW_HEIGHT = 56;
/** Load the next page this many rows before the end. */
const LOAD_AHEAD = 20;
const BUTTON = "inline-flex h-[30px] items-center gap-1.5 rounded-md px-3 text-[13px] font-semibold disabled:opacity-50";
/** Below this window width the preview pane becomes an overlay (DESIGN.md §7). */
export const OVERLAY_BELOW = 1100;

/** Whether the window is narrower than `OVERLAY_BELOW`, kept current while it resizes. */
function useNarrowWindow(): boolean {
  const [narrow, setNarrow] = useState(() => window.innerWidth < OVERLAY_BELOW);
  useEffect(() => {
    const update = () => setNarrow(window.innerWidth < OVERLAY_BELOW);
    update();
    window.addEventListener("resize", update);
    return () => window.removeEventListener("resize", update);
  }, []);
  return narrow;
}

const sameCandidate = (a: CandidateView | null, b: CandidateView) => a?.item.id === b.item.id && a.detector === b.detector;

/**
 * The Cleanup screen (K-5.7, DESIGN.md §7, §9): detector chips, the candidates with their reason
 * and confidence, a preview pane, and an action bar for what is selected. "Move to Trash" makes a
 * cleanup plan (the dry run, with a line per detector); nothing changes until it is confirmed.
 * Placeholders are shown but can't be selected: Kipple never reads them, so never checked them.
 *
 * Keyboard (DESIGN.md §11): in the list the arrow keys, Home, End and Page Up/Down move the current
 * row (the preview follows), Enter ticks it, Ctrl/⌘A ticks every row shown. Anywhere on the screen
 * outside a text field, K keeps and P never suggests what is ticked, else the current row, and
 * Delete/⌫ opens the dry run for it. Below 1100 px the preview is an overlay: Space toggles it,
 * Escape closes it and the focus goes back to the list.
 */
export function CleanupScreen({ initialDetector = null }: { initialDetector?: string | null }) {
  const intl = useIntl();
  const [detector, setDetector] = useState<string | null>(initialDetector);
  const [selection, setSelection] = useState<Selection>(new Map());
  const [current, setCurrent] = useState<CandidateView | null>(null);
  const [error, setError] = useState<Coded | null>(null);
  const narrow = useNarrowWindow();
  const [overlay, setOverlay] = useState(false);
  const listRef = useRef<HTMLDivElement>(null);
  const query = useCandidates(detector, detector !== "duplicate");
  const rows = useMemo(() => query.data?.pages.flatMap((p) => p.candidates) ?? [], [query.data]);
  const summary = useCandidateSummary();
  const { progress, finished } = useAnalysis();
  const refresh = useRefreshCandidates();
  const flow = usePlanFlow();
  const { applied } = useFeedback();
  // What the open plan was made from: the dialog's per-detector lines and file names.
  const asked = useRef<Selection>(new Map());
  const trash = trashName(intl, currentOs());

  const phase = flow.phase;
  useEffect(() => {
    if (phase.kind !== "done") return;
    // The toast with Undo (and the skipped banner) first, then the Trash reminder (DESIGN.md §9).
    applied(phase.report, "cleanup");
    setSelection(new Map());
    setCurrent(null);
    refresh();
  }, [phase, applied, refresh]);

  const moveToTrash = useCallback(
    (chosen: Selection) => {
      asked.current = chosen;
      void flow.start(() => commands.plansTrash(trashable(chosen)));
    },
    [flow],
  );

  const mark = useCallback(
    async (kind: "pinned" | "never_suggest", targets: MarkScope[]) => {
      setError(null);
      for (const target of targets) {
        const result = await commands.marksSet(kind, target).catch(() => null);
        if (result?.status !== "ok") {
          setError(result?.status === "error" ? result.error : { code: "unknown", params: {} });
          break;
        }
      }
      refresh();
    },
    [refresh],
  );

  /** What K, P and Delete act on: the ticked rows, else the current one. */
  const targets = (): CandidateView[] => (selection.size > 0 ? [...selection.values()] : current ? [current] : []);

  /** Keeps (pins) or never suggests the targets; the current row moves on past them. */
  const markTargets = (kind: "pinned" | "never_suggest", chosen: CandidateView[] = targets()) => {
    if (chosen.length === 0) return;
    const gone = new Set(chosen.map((c) => c.item.id));
    void mark(
      kind,
      [...gone].map((item_id) => ({ scope: "file", item_id })),
    );
    setSelection((s) => {
      const next = new Map(s);
      for (const id of gone) next.delete(id);
      return next;
    });
    if (current && gone.has(current.item.id)) {
      const at = rows.findIndex((c) => sameCandidate(current, c));
      const after = rows.slice(at + 1).find((c) => !gone.has(c.item.id));
      const before = rows.slice(0, Math.max(0, at)).reverse().find((c) => !gone.has(c.item.id));
      setCurrent(after ?? before ?? null);
    }
  };

  const trashTargets = () => {
    const chosen = selection.size > 0 ? selection : current && !current.item.is_placeholder ? new Map([[current.item.id, current]]) : null;
    if (chosen && trashable(chosen).length > 0) moveToTrash(chosen);
  };

  // K, P and Delete, wherever the focus is on the screen, except in a text field or another dialog.
  const onScreenKey = (e: KeyboardEvent) => {
    if (detector === "duplicate" || e.defaultPrevented || e.repeat || e.altKey || e.ctrlKey || e.metaKey) return;
    const target = e.target as HTMLElement;
    const dialog = target.closest('[role="dialog"], [role="alertdialog"]');
    if (isTyping(target) || (dialog && !dialog.hasAttribute("data-cleanup-preview"))) return;
    const key = e.key.toLowerCase();
    if (key === "k" || key === "p") {
      e.preventDefault();
      markTargets(key === "k" ? "pinned" : "never_suggest");
    } else if (e.key === "Delete" || e.key === "Backspace") {
      e.preventDefault();
      trashTargets();
    }
  };

  const show = (c: CandidateView, open: boolean) => {
    setCurrent(c);
    if (open && narrow) setOverlay(true);
  };
  const overlayOpen = narrow && overlay && current !== null;

  const total = summary.data?.count ?? 0;
  const analysing = (progress?.phase ?? "idle") !== "idle";
  const count = (code: string) => summary.data?.detectors.find((d) => d.detector === code);
  const trashCount = trashable(selection).length;

  return (
    <div className="flex min-h-0 flex-1 flex-col gap-3" onKeyDown={onScreenKey}>
      <AnalysisStatus progress={progress?.phase ?? "idle"} failed={finished?.outcome === "failed"} />
      {phase.kind === "done" && <TrashReminder report={phase.report} onDismiss={flow.cancel} />}
      {error && (
        <p role="alert" className="flex items-center justify-between gap-3 rounded-md bg-comb-soft px-3 py-2 text-comb">
          <FormattedMessage id={cleanupErrorKey(error.code)} />
          <button type="button" onClick={() => setError(null)} className="rounded-sm font-semibold underline">
            <FormattedMessage id="open.dismiss" />
          </button>
        </p>
      )}
      <div role="group" aria-label={intl.formatMessage({ id: "cleanup.detectors" })} className="flex shrink-0 gap-2 overflow-x-auto pb-1">
        <Chip icon={Layers} label={<FormattedMessage id="cleanup.all" />} count={total} bytes={summary.data?.reclaim_bytes ?? 0} pressed={detector === null} onClick={() => setDetector(null)} />
        {DETECTORS.map((d) => (
          <Chip
            key={d.code}
            icon={d.icon}
            label={<FormattedMessage id={d.label} />}
            count={count(d.code)?.count ?? 0}
            bytes={count(d.code)?.reclaim_bytes ?? 0}
            pressed={detector === d.code}
            onClick={() => setDetector(d.code)}
          />
        ))}
      </div>
      {summary.isSuccess && total === 0 && !analysing ? (
        <div className="grid flex-1 place-content-center">
          <EmptyState hen="happy" title={<FormattedMessage id="empty.cleanup.title" />} body={<FormattedMessage id="empty.cleanup.body" />} />
        </div>
      ) : detector === "duplicate" ? (
        <DuplicateResolver onTrash={moveToTrash} onError={setError} busy={phase.kind !== "idle" && phase.kind !== "done"} />
      ) : (
        <div className={`grid min-h-0 flex-1 gap-4 ${narrow ? "grid-cols-1" : "grid-cols-[minmax(0,1fr)_290px]"}`}>
          <div className="relative flex min-h-0 flex-col">
            <CandidateList
              detector={detector}
              query={query}
              rows={rows}
              listRef={listRef}
              selection={selection}
              onSelection={setSelection}
              current={current}
              onShow={show}
              onQuickLook={() => narrow && current && setOverlay((open) => !open)}
            />
            {selection.size > 0 && (
              <div className="absolute inset-x-2 bottom-2 flex items-center gap-3 rounded-[14px] bg-text py-2.5 ps-4 pe-2.5 text-bg shadow-3">
                <span role="status">
                  <b>
                    <FormattedMessage id="cleanup.selected" values={{ count: selection.size }} />
                  </b>
                  <span className="ms-1.5 text-[12.5px] opacity-70">{formatBytes(intl, selectionBytes(selection))}</span>
                </span>
                <div className="ms-auto flex gap-2">
                  <button type="button" aria-keyshortcuts="K" onClick={() => markTargets("pinned", [...selection.values()])} className={`${BUTTON} hover:bg-[rgba(127,127,127,.18)]`}>
                    <Pin size={15} strokeWidth={1.9} aria-hidden="true" />
                    <FormattedMessage id="cleanup.keep" />
                    <KeyHint>K</KeyHint>
                  </button>
                  <button
                    type="button"
                    aria-keyshortcuts="Delete"
                    disabled={trashCount === 0}
                    onClick={() => moveToTrash(selection)}
                    className={`${BUTTON} bg-comb text-on-comb hover:bg-comb-hover`}
                  >
                    <Trash2 size={15} strokeWidth={1.9} aria-hidden="true" />
                    <FormattedMessage id="cleanup.trash" values={{ count: trashCount, trash }} />
                  </button>
                </div>
              </div>
            )}
          </div>
          {!narrow && (
            <aside aria-label={intl.formatMessage({ id: "cleanup.preview" })} className="min-h-0 overflow-auto">
              {current ? (
                <CandidatePreview key={`${current.item.id}:${current.detector}`} candidate={current} onNeverSuggest={() => markTargets("never_suggest", [current])} />
              ) : (
                <p className="rounded-lg border border-dashed border-border p-4 text-muted">
                  <FormattedMessage id="cleanup.preview.none" />
                </p>
              )}
            </aside>
          )}
        </div>
      )}
      <PreviewOverlay open={overlayOpen} onClose={() => setOverlay(false)} returnFocus={listRef}>
        {current && <CandidatePreview key={`${current.item.id}:${current.detector}`} candidate={current} onNeverSuggest={() => markTargets("never_suggest", [current])} />}
      </PreviewOverlay>
      <PlanDialog
        phase={phase}
        title={<FormattedMessage id="cleanup.dialog.title" values={{ trash }} />}
        applyLabel={(n) => <FormattedMessage id="cleanup.trash" values={{ count: n, trash }} />}
        itemName={(id) => asked.current.get(id)?.item.name}
        details={(plan) => (
          <ul aria-label={intl.formatMessage({ id: "cleanup.dialog.byDetector" })} className="grid gap-1">
            {perDetector(asked.current, plan).map((t) => {
              const info = detectorInfo(t.detector);
              const Icon = info?.icon;
              return (
                <li key={t.detector} className="flex items-center gap-2">
                  {Icon && <Icon size={15} strokeWidth={1.9} aria-hidden="true" className="text-muted" />}
                  <span className="flex-1">{info ? <FormattedMessage id={info.label} /> : t.detector}</span>
                  <span className="font-mono text-xs text-muted tabular-nums">
                    {formatFiles(intl, t.count)} · {formatBytes(intl, t.bytes)}
                  </span>
                </li>
              );
            })}
          </ul>
        )}
        onApply={flow.apply}
        onCancel={flow.cancel}
      />
    </div>
  );
}

/** A key hint inside a button; the button's `aria-keyshortcuts` says it to screen readers. */
function KeyHint({ children }: { children: string }) {
  return (
    <span aria-hidden="true" className="ms-0.5">
      <Kbd>{children}</Kbd>
    </span>
  );
}

/**
 * The preview below 1100 px (DESIGN.md §7): a drawer over the list. It is a modal dialog, so the
 * focus moves into it and returns to the list when Escape, Space (outside a control) or its close
 * button closes it.
 */
function PreviewOverlay({
  open,
  onClose,
  returnFocus,
  children,
}: {
  open: boolean;
  onClose: () => void;
  /** Where the focus goes back to: Radix only returns it to a `Dialog.Trigger`, and there is none. */
  returnFocus: RefObject<HTMLElement | null>;
  children: React.ReactNode;
}) {
  const intl = useIntl();
  return (
    <Dialog.Root open={open} onOpenChange={(next) => !next && onClose()}>
      <Dialog.Portal>
        <Dialog.Overlay className="fixed inset-0 bg-bg/60" />
        <Dialog.Content
          aria-modal="true"
          aria-describedby={undefined}
          data-cleanup-preview=""
          onCloseAutoFocus={(e) => {
            e.preventDefault();
            returnFocus.current?.focus();
          }}
          onKeyDown={(e) => {
            if (e.key === " " && e.target === e.currentTarget) {
              e.preventDefault();
              onClose();
            }
          }}
          className="fixed inset-y-0 end-0 flex w-[min(340px,calc(100vw-32px))] flex-col gap-3 overflow-auto border-s border-border bg-bg p-4 text-text shadow-3"
        >
          <div className="flex items-center justify-between gap-3">
            <Dialog.Title className="font-display text-lg font-semibold font-soft">
              <FormattedMessage id="cleanup.preview" />
            </Dialog.Title>
            <Dialog.Close asChild>
              <IconButton icon={X} label={intl.formatMessage({ id: "quicklook.close" })} />
            </Dialog.Close>
          </div>
          {children}
        </Dialog.Content>
      </Dialog.Portal>
    </Dialog.Root>
  );
}

const ANALYSIS: Record<string, string> = {
  waiting: "cleanup.analysis.waiting",
  hashing: "cleanup.analysis.hashing",
  detecting: "cleanup.analysis.detecting",
};

/** What the hash pass and the detectors are doing, or that the last run failed. */
function AnalysisStatus({ progress, failed }: { progress: string; failed: boolean }) {
  const key = ANALYSIS[progress] ?? (failed ? "cleanup.analysis.failed" : null);
  if (!key) return null;
  return (
    <p role={failed && progress === "idle" ? "alert" : "status"} aria-live="polite" className="flex items-center gap-3 text-muted">
      <FormattedMessage id={key} />
      {failed && progress === "idle" && (
        <button type="button" onClick={() => void commands.detectorsRun().catch(() => {})} className="inline-flex items-center gap-1 rounded-sm font-semibold underline">
          <RefreshCw size={14} strokeWidth={1.9} aria-hidden="true" />
          <FormattedMessage id="cleanup.analysis.again" />
        </button>
      )}
    </p>
  );
}

function Chip({
  icon: Icon,
  label,
  count,
  bytes,
  pressed,
  onClick,
}: {
  icon: React.ComponentType<{ size?: number; strokeWidth?: number; "aria-hidden"?: "true"; className?: string }>;
  label: React.ReactNode;
  count: number;
  bytes: number;
  pressed: boolean;
  onClick: () => void;
}) {
  const intl = useIntl();
  return (
    <button
      type="button"
      aria-pressed={pressed}
      onClick={onClick}
      className={`flex shrink-0 items-center gap-2 rounded-full border px-3 py-1.5 text-[13px] shadow-1 ${
        pressed ? "border-yolk bg-yolk-soft" : "border-border bg-surface hover:bg-surface-2"
      } ${count === 0 && !pressed ? "text-muted" : ""}`}
    >
      <Icon size={15} strokeWidth={1.9} aria-hidden="true" className="text-muted" />
      <span className="font-semibold">{label}</span>{" "}
      <span className="font-mono text-xs text-muted tabular-nums">
        {intl.formatNumber(count)} · {formatBytes(intl, bytes)}
      </span>
    </button>
  );
}

/** The reason sentence of a candidate. */
function Reason({ candidate }: { candidate: CandidateView }) {
  const intl = useIntl();
  return <FormattedMessage id={reasonKey(candidate.reason)} values={reasonValues(intl, candidate.params)} />;
}

function CandidateList({
  detector,
  query,
  rows,
  listRef,
  selection,
  onSelection,
  current,
  onShow,
  onQuickLook,
}: {
  detector: string | null;
  query: ReturnType<typeof useCandidates>;
  rows: CandidateView[];
  listRef: RefObject<HTMLDivElement | null>;
  selection: Selection;
  onSelection: (s: Selection) => void;
  current: CandidateView | null;
  /** `open`: a click, which also opens the overlay when the window is narrow. */
  onShow: (c: CandidateView, open: boolean) => void;
  onQuickLook: () => void;
}) {
  const intl = useIntl();
  const idPrefix = useId();
  const hintId = useId();
  const virtualizer = useVirtualizer({
    count: rows.length,
    getScrollElement: () => listRef.current,
    estimateSize: () => ROW_HEIGHT,
    overscan: 8,
  });
  const visible = virtualizer.getVirtualItems();
  const lastVisible = visible.at(-1)?.index ?? -1;
  const { hasNextPage, isFetchingNextPage, fetchNextPage } = query;
  useEffect(() => {
    if (hasNextPage && !isFetchingNextPage && lastVisible >= rows.length - LOAD_AHEAD) void fetchNextPage();
  }, [hasNextPage, isFetchingNextPage, fetchNextPage, lastVisible, rows.length]);

  const at = current ? rows.findIndex((c) => sameCandidate(current, c)) : -1;
  const { scrollToIndex } = virtualizer;
  useEffect(() => {
    if (at >= 0) scrollToIndex(at);
  }, [at, scrollToIndex]);
  const rowId = (c: CandidateView) => `${idPrefix}-${c.item.id}-${c.detector}`;

  const selectable = rows.filter((c) => !c.item.is_placeholder);
  const chosen = selectable.filter((c) => selection.has(c.item.id)).length;
  const toggle = (c: CandidateView) => {
    if (c.item.is_placeholder) return;
    const next = new Map(selection);
    if (next.has(c.item.id)) next.delete(c.item.id);
    else next.set(c.item.id, c);
    onSelection(next);
  };
  const selectAll = (on: boolean) => {
    const next = new Map(selection);
    for (const c of selectable) {
      if (on) next.set(c.item.id, c);
      else next.delete(c.item.id);
    }
    onSelection(next);
  };
  const onKeyDown = (e: KeyboardEvent) => {
    if (e.altKey) return;
    if (hasModifier(e.nativeEvent) && e.key.toLowerCase() === "a") {
      e.preventDefault();
      selectAll(true);
      return;
    }
    if (e.ctrlKey || e.metaKey) return;
    if (e.key === " ") {
      e.preventDefault();
      if (!e.repeat) onQuickLook();
    } else if (e.key === "Enter") {
      e.preventDefault();
      const c = rows[at];
      if (c && !e.repeat) toggle(c);
    } else {
      const pageRows = Math.max(1, Math.floor((listRef.current?.clientHeight ?? 0) / ROW_HEIGHT) - 1);
      const next = moveSelection(e.key, at, rows.length, 1, pageRows);
      if (next === undefined) return;
      e.preventDefault();
      const c = rows[next];
      if (c) onShow(c, false);
    }
  };
  const title = detector ? detectorInfo(detector)?.label : undefined;
  const os = currentOs();

  return (
    <div className="flex min-h-0 flex-1 flex-col rounded-lg border border-border bg-surface shadow-1">
      <div className="flex items-center gap-3 border-b border-border px-3 py-2">
        <input
          type="checkbox"
          aria-label={intl.formatMessage({ id: "cleanup.selectAll" })}
          disabled={selectable.length === 0}
          checked={selectable.length > 0 && chosen === selectable.length}
          ref={(el) => {
            if (el) el.indeterminate = chosen > 0 && chosen < selectable.length;
          }}
          onChange={() => selectAll(chosen !== selectable.length)}
        />
        <h2 className="font-display text-lg font-semibold font-soft">
          <FormattedMessage id={title ?? "cleanup.all"} />
        </h2>
      </div>
      <p id={hintId} className="sr-only">
        <FormattedMessage id="cleanup.list.hint" values={{ selectAll: shortcutLabel("A"), trash: trashName(intl, os) }} />
      </p>
      {query.isError && (
        <p role="alert" className="m-3 rounded-md bg-comb-soft px-3 py-2 text-comb">
          <FormattedMessage id={cleanupErrorKey(query.error.message)} />
        </p>
      )}
      <div
        ref={listRef}
        role="listbox"
        tabIndex={0}
        aria-multiselectable="true"
        aria-label={intl.formatMessage({ id: "cleanup.list" })}
        aria-describedby={hintId}
        aria-activedescendant={at >= 0 ? rowId(rows[at]!) : undefined}
        aria-keyshortcuts="K P Delete"
        onKeyDown={onKeyDown}
        className="min-h-0 flex-1 overflow-auto pb-16 focus-visible:outline-offset-[-2px]"
      >
        <div style={{ height: virtualizer.getTotalSize(), position: "relative" }}>
          {visible.map((v) => {
            const c = rows[v.index]!;
            return (
              <CandidateRow
                key={`${c.item.id}:${c.detector}`}
                id={rowId(c)}
                candidate={c}
                checked={selection.has(c.item.id)}
                current={v.index === at}
                onToggle={() => {
                  listRef.current?.focus();
                  toggle(c);
                }}
                onShow={() => {
                  listRef.current?.focus();
                  onShow(c, true);
                }}
                style={{ position: "absolute", top: 0, left: 0, right: 0, height: v.size, transform: `translateY(${v.start}px)` }}
              />
            );
          })}
        </div>
        {query.isSuccess && rows.length === 0 && (
          <p className="p-4 text-muted">
            <FormattedMessage id="cleanup.none" />
          </p>
        )}
      </div>
    </div>
  );
}

/** One candidate: an option of the list, ticked (`aria-selected`) when it is in the selection. The
 * check mark is for the mouse; the keyboard ticks with Enter. */
function CandidateRow({
  id,
  candidate: c,
  checked,
  current,
  onToggle,
  onShow,
  style,
}: {
  id: string;
  candidate: CandidateView;
  checked: boolean;
  current: boolean;
  onToggle: () => void;
  onShow: () => void;
  style: React.CSSProperties;
}) {
  const intl = useIntl();
  const info = detectorInfo(c.detector);
  const Icon = c.item.is_placeholder ? Cloud : (info?.icon ?? Layers);
  const confidence = confidenceOf(c.confidence);
  const placeholder = c.item.is_placeholder;
  const size = placeholder ? "—" : formatBytes(intl, c.reclaim_bytes ?? 0);
  const ticked = checked && !placeholder;
  // DESIGN.md §11: the reason, confidence and size are part of the row's name. It comes from what
  // the row shows, with hidden commas, so the name holds the visible text (WCAG 2.5.3).
  return (
    <div
      id={id}
      role="option"
      aria-selected={ticked}
      aria-disabled={placeholder || undefined}
      style={style}
      onClick={onShow}
      className={`flex cursor-default items-center gap-3 border-b border-border/50 px-3 ${current ? "bg-yolk-soft outline-2 -outline-offset-2 outline-yolk" : ticked ? "bg-surface-2" : ""} ${
        placeholder ? "opacity-60" : ""
      }`}
    >
      <span
        aria-hidden="true"
        data-check=""
        onClick={(e) => {
          e.stopPropagation();
          onToggle();
        }}
        className={`grid size-4 shrink-0 place-items-center rounded-[4px] border ${ticked ? "border-yolk bg-yolk text-bg" : "border-border bg-surface"} ${
          placeholder ? "" : "cursor-pointer"
        }`}
      >
        {ticked && <Check size={12} strokeWidth={2.6} />}
      </span>
      <span className="flex min-w-0 flex-1 items-center gap-3 py-2 text-start">
        <Icon size={18} strokeWidth={1.9} aria-hidden="true" className="shrink-0 text-muted" />
        <span className="grid min-w-0 flex-1">
          <span className="truncate font-semibold" title={c.item.path}>
            {c.item.name}
            <Comma />
          </span>{" "}
          <span className="flex min-w-0 items-center gap-2 text-[12.5px] text-muted">
            {placeholder && (
              <span className="shrink-0 rounded-full bg-sky-soft px-2 text-sky">
                <FormattedMessage id="browse.status.placeholder" />
                <Comma />
              </span>
            )}{" "}
            <span className="truncate">
              <Reason candidate={c} />
              {!placeholder && <Comma />}
            </span>
          </span>
        </span>{" "}
        {!placeholder && <ConfidenceEggs eggs={confidence.eggs} label={confidence.label} after={<Comma />} />}{" "}
        <span aria-hidden={placeholder || undefined} className="w-20 shrink-0 text-end font-mono text-xs tabular-nums">
          {size}
        </span>
      </span>
    </div>
  );
}

/** A comma for screen readers, at the end of a part of a row's name; the space after it is a text
 * node between the parts, which takes no room in a grid or flex row. (Browsers put a space before
 * it too, as `sr-only` takes it out of the flow; screen readers don't read that.) */
function Comma() {
  return <span className="sr-only">,</span>;
}

/** The preview pane: the candidate, why it is suggested and how sure Kipple is, its metadata. */
function CandidatePreview({ candidate: c, onNeverSuggest }: { candidate: CandidateView; onNeverSuggest: () => void }) {
  const detail = useItemDetail(c.item.id);
  const { reveal, error, dismissError } = useOpenItem();
  const confidence = confidenceOf(c.confidence);
  const info = detectorInfo(c.detector);
  return (
    <div className="grid gap-3 rounded-lg border border-border bg-surface p-3.5 shadow-1">
      {info && (
        <span className="justify-self-start rounded-full bg-surface-2 px-2 py-0.5 text-[12px] font-semibold">
          <FormattedMessage id={info.label} />
        </span>
      )}
      <div className="grid gap-1.5 rounded-md border border-border bg-surface-2 px-3 py-2.5 text-[13px]">
        <ConfidenceEggs eggs={confidence.eggs} label={confidence.label} showLabel />
        <span>
          <Reason candidate={c} />
        </span>
        {c.item.is_placeholder && (
          <span className="text-muted">
            <FormattedMessage id="cleanup.placeholder" />
          </span>
        )}
      </div>
      {detail.data && <MetadataPanel detail={detail.data} />}
      {error && (
        <p role="alert" className="rounded-md bg-comb-soft px-3 py-2 text-comb">
          <FormattedMessage id={error} />{" "}
          <button type="button" onClick={dismissError} className="font-semibold underline">
            <FormattedMessage id="open.dismiss" />
          </button>
        </p>
      )}
      <div className="flex flex-wrap gap-2">
        <button type="button" aria-keyshortcuts="P" onClick={onNeverSuggest} className={`${BUTTON} border border-border bg-surface hover:bg-surface-2`}>
          <EyeOff size={15} strokeWidth={1.9} aria-hidden="true" />
          <FormattedMessage id="cleanup.neverSuggest" />
          <KeyHint>P</KeyHint>
        </button>
        <button type="button" onClick={() => void reveal(c.item.id)} className={`${BUTTON} hover:bg-surface-2`}>
          <ExternalLink size={15} strokeWidth={1.9} aria-hidden="true" />
          <FormattedMessage id="open.action.reveal" />
        </button>
      </div>
    </div>
  );
}
