// SPDX-License-Identifier: GPL-3.0-or-later
// Overview (K-5.6, DESIGN.md §10, design.html "OVERVIEW"): the kipple meter with "Review
// cleanup", a card per detector, space saved with its sparkline (K-5.9), the Trash reminder and
// the latest History. The recovery banner sits above every screen (App), so above this one too.
import { Sparkles, Trash2, Undo2 } from "lucide-react";
import { FormattedMessage, useIntl } from "react-intl";

import type { CandidatesSummary, HistoryBatch } from "../../bindings";
import { Banner, BUTTON_SM } from "../../components/Banner";
import { EmptyState } from "../../components/EmptyState";
import { Hen } from "../../components/Hen";
import { formatBytes, formatFiles, trashName } from "../../i18n/format";
import { currentOs } from "../../shell/platform";
import { foundDetectors } from "../cleanup/model";
import { useAnalysis, useCandidateSummary } from "../cleanup/useCleanup";
import { useFeedback } from "../feedback/FeedbackProvider";
import { batchIcon } from "../history/icons";
import { canUndo } from "../history/model";
import { dayKey, parseDay, partOfDay, savedSeries, useRecentHistory, useScanned, useStats, useTrashUsage } from "./useOverview";

const CARD = "rounded-lg border border-border bg-surface shadow-1";
const PRIMARY =
  "inline-flex h-[34px] items-center gap-2 rounded-md bg-yolk px-3.5 font-semibold text-on-yolk shadow-1 hover:bg-yolk-hover";

/** Where Overview's links lead: Cleanup (on a detector's chip, or all), or History. */
export interface OverviewProps {
  onReview: (detector: string | null) => void;
  onHistory: () => void;
}

export function OverviewScreen({ onReview, onHistory }: OverviewProps) {
  const summary = useCandidateSummary();
  const scanned = useScanned();
  const { progress } = useAnalysis();
  const analysing = (progress?.phase ?? "idle") !== "idle";

  if (scanned.isSuccess && (scanned.data?.files ?? 0) === 0 && !analysing) {
    return (
      <div className="grid flex-1 place-content-center">
        <EmptyState hen="nesting" title={<FormattedMessage id="empty.overview.title" />} body={<FormattedMessage id="empty.overview.body" />} />
      </div>
    );
  }
  return (
    <div className="grid gap-4">
      <p className="font-display text-[20px] font-semibold tracking-[-0.01em] font-soft">
        <FormattedMessage id="overview.greeting" values={{ part: partOfDay(new Date().getHours()) }} />
      </p>
      <div className="grid items-start gap-4 lg:grid-cols-[1.55fr_1fr]">
        <div className="grid gap-4">
          <Hero summary={summary.data} scannedBytes={scanned.data?.bytes ?? 0} scannedFiles={scanned.data?.files ?? 0} analysing={analysing} onReview={() => onReview(null)} />
          {summary.data && <DetectorCards summary={summary.data} onReview={onReview} />}
        </div>
        <div className="grid gap-4">
          <SavedCard />
          <TrashReminderBanner />
          <RecentHistory onHistory={onHistory} />
        </div>
      </div>
    </div>
  );
}

/** The kipple meter: reclaimable bytes as a share of what the scans found. */
function Meter({ reclaim, scanned }: { reclaim: number; scanned: number }) {
  const intl = useIntl();
  const circumference = 2 * Math.PI * 42;
  const share = scanned > 0 ? Math.min(1, reclaim / scanned) : 0;
  const size = formatBytes(intl, reclaim);
  const whole = formatBytes(intl, scanned);
  return (
    <div
      role="img"
      aria-label={intl.formatMessage({ id: "overview.meter.label" }, { size, scanned: whole })}
      className="relative size-[168px] shrink-0"
    >
      <svg viewBox="0 0 100 100" className="size-full -rotate-90" aria-hidden="true">
        <circle cx="50" cy="50" r="42" fill="none" stroke="var(--surface-3)" strokeWidth="10" />
        <circle
          data-testid="meter-arc"
          cx="50"
          cy="50"
          r="42"
          fill="none"
          stroke="var(--yolk)"
          strokeWidth="10"
          strokeLinecap="round"
          strokeDasharray={`${(share * circumference).toFixed(1)} ${circumference.toFixed(1)}`}
          className="transition-[stroke-dasharray] duration-700 ease-out"
        />
      </svg>
      <div aria-hidden="true" className="absolute inset-0 grid place-content-center text-center">
        <b className="font-display text-[30px] leading-none font-bold tracking-[-0.03em] tabular-nums">{size}</b>
        <span className="mt-1 text-[11.5px] text-muted">
          <FormattedMessage id="overview.meter.of" values={{ scanned: whole }} />
        </span>
      </div>
    </div>
  );
}

function Hero({
  summary,
  scannedBytes,
  scannedFiles,
  analysing,
  onReview,
}: {
  summary?: CandidatesSummary;
  scannedBytes: number;
  scannedFiles: number;
  analysing: boolean;
  onReview: () => void;
}) {
  const intl = useIntl();
  const count = summary?.count ?? 0;
  const clean = summary !== undefined && count === 0 && !analysing;
  return (
    <section className={`${CARD} relative grid items-center gap-[22px] overflow-hidden p-[22px] sm:grid-cols-[auto_1fr]`}>
      {/* The yolk egg in the corner (DESIGN.md §5: the egg radius is for brand moments). */}
      <span aria-hidden="true" className="absolute -top-[60px] -right-[60px] h-[260px] w-[220px] rounded-egg bg-yolk-soft opacity-70" />
      <div className="relative">
        <Meter reclaim={summary?.reclaim_bytes ?? 0} scanned={scannedBytes} />
      </div>
      <div className="relative grid gap-1.5 pr-[88px]">
        <h2 className="font-display text-[25px] leading-[1.15] font-semibold tracking-[-0.015em] font-soft">
          {clean ? <FormattedMessage id="empty.cleanup.title" /> : <FormattedMessage id="overview.found" values={{ count }} />}
        </h2>
        <p className="text-muted">
          {clean ? (
            <FormattedMessage id="overview.clean.body" values={{ count: scannedFiles }} />
          ) : (
            <FormattedMessage id="overview.found.body" values={{ trash: trashName(intl, currentOs()) }} />
          )}
        </p>
        {analysing && (
          <p role="status" className="text-[13px] text-muted">
            <FormattedMessage id="overview.analysing" />
          </p>
        )}
        {!clean && (
          <div className="pt-2.5">
            <button type="button" className={PRIMARY} onClick={onReview} disabled={count === 0}>
              <Sparkles size={16} strokeWidth={1.9} aria-hidden="true" />
              <FormattedMessage id="overview.review" />
            </button>
          </div>
        )}
      </div>
      <Hen state={clean ? "happy" : "idle"} className="absolute right-4 -bottom-1.5 size-[92px]" />
    </section>
  );
}

/** A card per detector that found something, in Cleanup's chip order; each opens its chip. */
function DetectorCards({ summary, onReview }: { summary: CandidatesSummary; onReview: (detector: string) => void }) {
  const intl = useIntl();
  const found = foundDetectors(summary);
  if (found.length === 0) return null;
  return (
    <section aria-label={intl.formatMessage({ id: "overview.detectors" })}>
      <ul className="grid grid-cols-2 gap-2.5 xl:grid-cols-3">
        {found.map(({ code, icon: Icon, label, count, bytes }) => (
          <li key={code}>
            <button
              type="button"
              onClick={() => onReview(code)}
              className={`${CARD} grid w-full gap-2 p-3.5 text-left transition-shadow duration-200 hover:shadow-2`}
            >
              <span aria-hidden="true" className="grid size-8 place-items-center rounded-md bg-surface-2 text-muted">
                <Icon size={16} strokeWidth={1.9} />
              </span>
              <b className="font-semibold">
                <FormattedMessage id={label} />
              </b>
              <span className="font-display text-[22px] leading-none font-bold tabular-nums">{formatBytes(intl, bytes)}</span>
              <span className="text-[12.5px] text-muted">{formatFiles(intl, count)}</span>
            </button>
          </li>
        ))}
      </ul>
    </section>
  );
}

/** A line of the cumulative bytes saved, drawn in the 200 × 40 box of design.html. */
function Sparkline({ points }: { points: number[] }) {
  const max = Math.max(...points);
  const min = Math.min(...points);
  const y = (v: number) => (max === min ? 20 : 36 - ((v - min) / (max - min)) * 31);
  const step = points.length > 1 ? 200 / (points.length - 1) : 0;
  const line = points.map((v, i) => `${i ? "L" : "M"}${(i * step).toFixed(1)} ${y(v).toFixed(1)}`).join(" ");
  return (
    <svg data-testid="sparkline" viewBox="0 0 200 40" preserveAspectRatio="none" aria-hidden="true" className="mt-1.5 h-10 w-full">
      <path d={`${line} L200 40 L0 40Z`} fill="var(--sage)" opacity=".12" />
      <path d={line} fill="none" stroke="var(--sage)" strokeWidth="2.4" strokeLinecap="round" strokeLinejoin="round" />
    </svg>
  );
}

/** Space saved and files tidied (K-5.9). */
function SavedCard() {
  const intl = useIntl();
  const stats = useStats();
  if (!stats.data) return null;
  const { bytes_reclaimed, files_tidied, since } = stats.data;
  const series = savedSeries(stats.data, dayKey(new Date()));
  return (
    <section className={`${CARD} grid gap-1 p-4`}>
      <h2 className="text-[12px] font-medium text-muted">
        {since ? (
          <FormattedMessage id="overview.saved.since" values={{ date: intl.formatDate(parseDay(since), { month: "long", year: "numeric" }) }} />
        ) : (
          <FormattedMessage id="overview.saved" />
        )}
      </h2>
      <span className="font-display text-[40px] leading-none font-bold tracking-[-0.03em] tabular-nums">
        {formatBytes(intl, bytes_reclaimed ?? 0)}
      </span>
      <span className="text-[12.5px] text-muted">
        <FormattedMessage id="overview.tidied" values={{ count: files_tidied ?? 0 }} />
      </span>
      {(bytes_reclaimed ?? 0) > 0 && <Sparkline points={series} />}
    </section>
  );
}

/** DESIGN.md §9: what is in the Trash still takes space until the Trash is emptied. */
function TrashReminderBanner() {
  const intl = useIntl();
  const usage = useTrashUsage();
  const stats = useStats();
  const trash = trashName(intl, currentOs());
  const bytes = usage.data?.bytes;
  const known = bytes !== null && bytes !== undefined;
  // Without a size (macOS without Full Disk Access), only once Kipple has trashed something.
  if (known ? bytes === 0 : (stats.data?.bytes_reclaimed ?? 0) === 0) return null;
  return (
    <Banner
      kind="ok"
      icon={Trash2}
      title={
        known ? (
          <FormattedMessage id="overview.trash.title" values={{ size: formatBytes(intl, bytes), trash }} />
        ) : (
          <FormattedMessage id="overview.trash.unknown" values={{ trash }} />
        )
      }
    >
      <FormattedMessage id="overview.trash.body" values={{ trash }} />
    </Banner>
  );
}

function RecentHistory({ onHistory }: { onHistory: () => void }) {
  const recent = useRecentHistory();
  return (
    <section className={CARD}>
      <div className="flex items-center justify-between px-[14px] pt-3 pb-1">
        <h2 className="font-semibold">
          <FormattedMessage id="nav.history" />
        </h2>
        <button type="button" onClick={onHistory} className="rounded-sm text-[12.5px] font-semibold text-yolk-ink underline-offset-2 hover:underline">
          <FormattedMessage id="overview.history.all" />
        </button>
      </div>
      {recent.data && recent.data.length > 0 ? (
        <ul>
          {recent.data.map((batch) => (
            <HistoryItem key={batch.id} batch={batch} />
          ))}
        </ul>
      ) : (
        <p className="px-[14px] pb-3 text-[13px] text-muted">
          <FormattedMessage id="empty.history.title" />
        </p>
      )}
    </section>
  );
}

function HistoryItem({ batch }: { batch: HistoryBatch }) {
  const intl = useIntl();
  const feedback = useFeedback();
  const { icon: Icon, color } = batchIcon(batch.source);
  const at = batch.created_at ?? 0;
  const today = dayKey(new Date(at)) === dayKey(new Date());
  const interrupted = batch.status === "interrupted";
  return (
    <li className="grid grid-cols-[auto_1fr_auto] items-center gap-3 border-t border-border px-[14px] py-3 first:border-t-0">
      <span className={`grid size-[30px] place-items-center rounded-full ${color}`} aria-hidden="true">
        <Icon size={15} strokeWidth={1.9} />
      </span>
      <div className="min-w-0">
        <b className="text-[13px] font-semibold">
          <FormattedMessage
            id="history.title"
            values={{ source: batch.source, count: (interrupted ? batch.op_count : batch.done) ?? 0, trash: trashName(intl, currentOs()) }}
          />
        </b>
        <div className="text-[12.5px] text-muted">
          {today ? intl.formatTime(at, { hour: "2-digit", minute: "2-digit" }) : intl.formatDate(at, { day: "numeric", month: "short" })}
        </div>
      </div>
      {canUndo(batch) && (
        <button type="button" disabled={feedback.busy} onClick={() => void feedback.undo(batch.id ?? 0)} className={BUTTON_SM}>
          <Undo2 size={14} strokeWidth={1.9} aria-hidden="true" />
          <FormattedMessage id="history.undo" />
        </button>
      )}
    </li>
  );
}
