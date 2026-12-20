// SPDX-License-Identifier: GPL-3.0-or-later
import { useVirtualizer } from "@tanstack/react-virtual";
import { Cloud, ExternalLink, EyeOff, Layers, Pin, RefreshCw, Trash2 } from "lucide-react";
import { type KeyboardEvent, useCallback, useEffect, useMemo, useRef, useState } from "react";
import { FormattedMessage, useIntl } from "react-intl";

import { type CandidateView, type Coded, commands, type MarkScope } from "../../bindings";
import { ConfidenceEggs } from "../../components/ConfidenceEggs";
import { EmptyState } from "../../components/EmptyState";
import { formatBytes, formatFiles, trashName } from "../../i18n/format";
import { currentOs } from "../../shell/platform";
import { MetadataPanel } from "../browse/MetadataPanel";
import { useItemDetail } from "../browse/useItemDetail";
import { useOpenItem } from "../browse/useOpenItem";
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

/**
 * The Cleanup screen (K-5.7, DESIGN.md §7, §9): detector chips, the candidates with their reason
 * and confidence, a preview pane, and an action bar for what is selected. "Move to Trash" makes a
 * cleanup plan (the dry run, with a line per detector); nothing changes until it is confirmed.
 * Placeholders are shown but can't be selected: Kipple never reads them, so never checked them.
 */
export function CleanupScreen() {
  const intl = useIntl();
  const [detector, setDetector] = useState<string | null>(null);
  const [selection, setSelection] = useState<Selection>(new Map());
  const [current, setCurrent] = useState<CandidateView | null>(null);
  const [error, setError] = useState<Coded | null>(null);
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

  const keepSelected = () => {
    void mark(
      "pinned",
      [...selection.keys()].map((item_id) => ({ scope: "file", item_id })),
    );
    setSelection(new Map());
  };

  const total = summary.data?.count ?? 0;
  const analysing = (progress?.phase ?? "idle") !== "idle";
  const count = (code: string) => summary.data?.detectors.find((d) => d.detector === code);
  const trashCount = trashable(selection).length;

  return (
    <div className="flex min-h-0 flex-1 flex-col gap-3">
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
        <div className="grid min-h-0 flex-1 grid-cols-[minmax(0,1fr)_290px] gap-4">
          <div className="relative flex min-h-0 flex-col">
            <CandidateList
              detector={detector}
              selection={selection}
              onSelection={setSelection}
              current={current}
              onCurrent={setCurrent}
              onTrash={() => trashCount > 0 && moveToTrash(selection)}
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
                  <button type="button" onClick={keepSelected} className={`${BUTTON} hover:bg-[rgba(127,127,127,.18)]`}>
                    <Pin size={15} strokeWidth={1.9} aria-hidden="true" />
                    <FormattedMessage id="cleanup.keep" />
                  </button>
                  <button
                    type="button"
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
          <aside aria-label={intl.formatMessage({ id: "cleanup.preview" })} className="min-h-0 overflow-auto">
            {current ? (
              <CandidatePreview
                key={`${current.item.id}:${current.detector}`}
                candidate={current}
                onNeverSuggest={() => {
                  void mark("never_suggest", [{ scope: "file", item_id: current.item.id }]);
                  setSelection((s) => without(s, current.item.id));
                  setCurrent(null);
                }}
              />
            ) : (
              <p className="rounded-lg border border-dashed border-border p-4 text-muted">
                <FormattedMessage id="cleanup.preview.none" />
              </p>
            )}
          </aside>
        </div>
      )}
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

function without(selection: Selection, id: number): Selection {
  const next = new Map(selection);
  next.delete(id);
  return next;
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
  selection,
  onSelection,
  current,
  onCurrent,
  onTrash,
}: {
  detector: string | null;
  selection: Selection;
  onSelection: (s: Selection) => void;
  current: CandidateView | null;
  onCurrent: (c: CandidateView) => void;
  onTrash: () => void;
}) {
  const intl = useIntl();
  const query = useCandidates(detector);
  const rows = useMemo(() => query.data?.pages.flatMap((p) => p.candidates) ?? [], [query.data]);
  const scrollRef = useRef<HTMLDivElement>(null);
  const virtualizer = useVirtualizer({
    count: rows.length,
    getScrollElement: () => scrollRef.current,
    estimateSize: () => ROW_HEIGHT,
    overscan: 8,
  });
  const visible = virtualizer.getVirtualItems();
  const lastVisible = visible.at(-1)?.index ?? -1;
  const { hasNextPage, isFetchingNextPage, fetchNextPage } = query;
  useEffect(() => {
    if (hasNextPage && !isFetchingNextPage && lastVisible >= rows.length - LOAD_AHEAD) void fetchNextPage();
  }, [hasNextPage, isFetchingNextPage, fetchNextPage, lastVisible, rows.length]);

  const selectable = rows.filter((c) => !c.item.is_placeholder);
  const chosen = selectable.filter((c) => selection.has(c.item.id)).length;
  const toggle = (c: CandidateView) => {
    const next = new Map(selection);
    if (next.has(c.item.id)) next.delete(c.item.id);
    else next.set(c.item.id, c);
    onSelection(next);
  };
  const toggleAll = () => {
    const next = new Map(selection);
    if (chosen === selectable.length) for (const c of selectable) next.delete(c.item.id);
    else for (const c of selectable) next.set(c.item.id, c);
    onSelection(next);
  };
  const onKeyDown = (e: KeyboardEvent) => {
    if ((e.key === "Delete" || e.key === "Backspace") && selection.size > 0) {
      e.preventDefault();
      onTrash();
    }
  };
  const title = detector ? detectorInfo(detector)?.label : undefined;

  return (
    <div className="flex min-h-0 flex-1 flex-col rounded-lg border border-border bg-surface shadow-1" onKeyDown={onKeyDown}>
      <div className="flex items-center gap-3 border-b border-border px-3 py-2">
        <input
          type="checkbox"
          aria-label={intl.formatMessage({ id: "cleanup.selectAll" })}
          disabled={selectable.length === 0}
          checked={selectable.length > 0 && chosen === selectable.length}
          ref={(el) => {
            if (el) el.indeterminate = chosen > 0 && chosen < selectable.length;
          }}
          onChange={toggleAll}
        />
        <h2 className="font-display text-lg font-semibold font-soft">
          <FormattedMessage id={title ?? "cleanup.all"} />
        </h2>
      </div>
      {query.isError && (
        <p role="alert" className="m-3 rounded-md bg-comb-soft px-3 py-2 text-comb">
          <FormattedMessage id={cleanupErrorKey(query.error.message)} />
        </p>
      )}
      <div
        ref={scrollRef}
        role="list"
        aria-label={intl.formatMessage({ id: "cleanup.list" })}
        className="min-h-0 flex-1 overflow-auto pb-16"
      >
        <div style={{ height: virtualizer.getTotalSize(), position: "relative" }}>
          {visible.map((v) => {
            const c = rows[v.index]!;
            return (
              <CandidateRow
                key={`${c.item.id}:${c.detector}`}
                candidate={c}
                checked={selection.has(c.item.id)}
                current={current?.item.id === c.item.id && current.detector === c.detector}
                onToggle={() => toggle(c)}
                onShow={() => onCurrent(c)}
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

function CandidateRow({
  candidate: c,
  checked,
  current,
  onToggle,
  onShow,
  style,
}: {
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
  // DESIGN.md §10: the reason, confidence and size are part of the row's name.
  const name = [
    c.item.name,
    intl.formatMessage({ id: reasonKey(c.reason) }, reasonValues(intl, c.params)),
    intl.formatMessage({ id: confidence.label }),
    placeholder ? intl.formatMessage({ id: "browse.status.placeholder" }) : size,
  ].join(", ");
  return (
    <div
      role="listitem"
      style={style}
      aria-disabled={placeholder || undefined}
      className={`flex items-center gap-3 border-b border-border/50 px-3 ${current ? "bg-yolk-soft" : checked ? "bg-surface-2" : ""} ${
        placeholder ? "opacity-60" : ""
      }`}
    >
      <input
        type="checkbox"
        aria-label={intl.formatMessage({ id: "cleanup.select" }, { name: c.item.name })}
        disabled={placeholder}
        checked={checked && !placeholder}
        onChange={onToggle}
      />
      <button type="button" aria-label={name} aria-pressed={current} onClick={onShow} className="flex min-w-0 flex-1 items-center gap-3 py-2 text-start">
        <Icon size={18} strokeWidth={1.9} aria-hidden="true" className="shrink-0 text-muted" />
        <span className="grid min-w-0 flex-1">
          <span className="truncate font-semibold" title={c.item.path}>
            {c.item.name}
          </span>
          <span className="flex min-w-0 items-center gap-2 text-[12.5px] text-muted">
            {placeholder && (
              <span className="shrink-0 rounded-full bg-sky-soft px-2 text-sky">
                <FormattedMessage id="browse.status.placeholder" />
              </span>
            )}
            <span className="truncate">
              <Reason candidate={c} />
            </span>
          </span>
        </span>
        {!placeholder && <ConfidenceEggs eggs={confidence.eggs} label={confidence.label} />}
        <span className="w-20 shrink-0 text-end font-mono text-xs tabular-nums">{size}</span>
      </button>
    </div>
  );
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
        <button type="button" onClick={onNeverSuggest} className={`${BUTTON} border border-border bg-surface hover:bg-surface-2`}>
          <EyeOff size={15} strokeWidth={1.9} aria-hidden="true" />
          <FormattedMessage id="cleanup.neverSuggest" />
        </button>
        <button type="button" onClick={() => void reveal(c.item.id)} className={`${BUTTON} hover:bg-surface-2`}>
          <ExternalLink size={15} strokeWidth={1.9} aria-hidden="true" />
          <FormattedMessage id="open.action.reveal" />
        </button>
      </div>
    </div>
  );
}
