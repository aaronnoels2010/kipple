// SPDX-License-Identifier: GPL-3.0-or-later
import { useInfiniteQuery, useQuery } from "@tanstack/react-query";
import {
  ChevronRight,
  FolderInput,
  FolderTree,
  type LucideIcon,
  PencilLine,
  RotateCcw,
  Trash2,
  Undo2,
  Workflow,
} from "lucide-react";
import { type ReactNode, useId, useMemo, useState } from "react";
import { FormattedMessage, useIntl } from "react-intl";

import { commands, type HistoryBatch, type HistoryEntry } from "../../bindings";
import { BUTTON_SM, BUTTON_SM_PRIMARY } from "../../components/Banner";
import { EmptyState } from "../../components/EmptyState";
import { Notice } from "../../components/Notice";
import { formatBytes, trashName } from "../../i18n/format";
import { currentOs } from "../../shell/platform";
import { useRecovery } from "../feedback/Banners";
import { useFeedback } from "../feedback/FeedbackProvider";
import { applyErrorKey } from "../plans/codes";
import { canUndo, groupByDay, leftOut, relativeDay, SOURCES, type Source } from "./model";

const PAGE = 50;

const ICONS: Record<string, { icon: LucideIcon; color: string }> = {
  cleanup: { icon: Trash2, color: "text-comb bg-comb-soft" },
  manual: { icon: Trash2, color: "text-comb bg-comb-soft" },
  rename: { icon: PencilLine, color: "text-sky bg-sky-soft" },
  tidy: { icon: FolderTree, color: "text-sage bg-sage-soft" },
  move: { icon: FolderInput, color: "text-yolk-ink bg-yolk-soft" },
  rule: { icon: Workflow, color: "text-yolk-ink bg-yolk-soft" },
  undo: { icon: Undo2, color: "text-muted bg-surface-2" },
  retry: { icon: RotateCcw, color: "text-muted bg-surface-2" },
};

class HistoryError extends Error {}

/** History (K-4.10, DESIGN.md §10): every batch, newest first, grouped by day and filterable by
 * source, with Undo per batch and per operation, Resume / Roll back for an interrupted one, and
 * what was skipped. */
export function HistoryScreen() {
  const intl = useIntl();
  const [sources, setSources] = useState<Source[]>([]);
  const query = useInfiniteQuery({
    queryKey: ["history", "list", sources],
    initialPageParam: null as number | null,
    queryFn: async ({ pageParam }) => {
      const result = await commands.historyList(pageParam, sources, PAGE);
      if (result.status === "error") throw new HistoryError(result.error.code);
      return result.data;
    },
    getNextPageParam: (page) => page.next ?? undefined,
  });
  const batches = useMemo(() => query.data?.pages.flatMap((p) => p.batches) ?? [], [query.data]);
  const days = useMemo(() => groupByDay(batches), [batches]);

  const toggle = (source: Source | null) =>
    setSources((current) => (source === null ? [] : current.includes(source) ? current.filter((s) => s !== source) : [...current, source]));

  return (
    <div className="flex min-h-0 flex-1 flex-col gap-4">
      <div role="group" aria-label={intl.formatMessage({ id: "history.filter" })} className="flex flex-wrap gap-1.5">
        <Chip pressed={sources.length === 0} onClick={() => toggle(null)}>
          <FormattedMessage id="history.filter.all" />
        </Chip>
        {SOURCES.map((s) => (
          <Chip key={s} pressed={sources.includes(s)} onClick={() => toggle(s)}>
            <FormattedMessage id="history.source" values={{ source: s }} />
          </Chip>
        ))}
      </div>

      {query.isError ? (
        <Notice kind="error">
          <FormattedMessage id="history.error.load" />
          <button type="button" onClick={() => void query.refetch()} className="ms-3 font-semibold underline">
            <FormattedMessage id="locations.retry" />
          </button>
        </Notice>
      ) : query.isPending ? (
        <p role="status" className="text-muted">
          <FormattedMessage id="history.loading" />
        </p>
      ) : batches.length === 0 ? (
        <div className="grid flex-1 place-content-center">
          <EmptyState
            hen="nesting"
            title={<FormattedMessage id={sources.length ? "history.noMatches.title" : "empty.history.title"} />}
            body={<FormattedMessage id={sources.length ? "history.noMatches.body" : "empty.history.body"} />}
          />
        </div>
      ) : (
        <div className="flex flex-col gap-5">
          {days.map((day) => (
            <DayGroup key={day.key} start={day.start} batches={day.batches} />
          ))}
          {query.hasNextPage && (
            <div>
              <button type="button" disabled={query.isFetchingNextPage} onClick={() => void query.fetchNextPage()} className={BUTTON_SM}>
                <FormattedMessage id="history.more" />
              </button>
            </div>
          )}
        </div>
      )}
    </div>
  );
}

function Chip({ pressed, onClick, children }: { pressed: boolean; onClick: () => void; children: ReactNode }) {
  return (
    <button
      type="button"
      aria-pressed={pressed}
      onClick={onClick}
      className={`h-[30px] rounded-full border px-3 text-[13px] font-semibold ${
        pressed ? "border-yolk-ink/40 bg-yolk-soft text-yolk-ink" : "border-border bg-surface text-muted hover:bg-surface-2"
      }`}
    >
      {children}
    </button>
  );
}

function DayGroup({ start, batches }: { start: number; batches: HistoryBatch[] }) {
  const intl = useIntl();
  const id = useId();
  const relative = relativeDay(start, Date.now());
  const sameYear = new Date(start).getFullYear() === new Date().getFullYear();
  return (
    <section aria-labelledby={id}>
      <h2 id={id} className="mb-2 text-[13px] font-semibold tracking-wide text-muted uppercase">
        {relative ? (
          <FormattedMessage id={relative === "today" ? "history.day.today" : "history.day.yesterday"} />
        ) : (
          intl.formatDate(start, { weekday: "long", day: "numeric", month: "long", year: sameYear ? undefined : "numeric" })
        )}
      </h2>
      <ul className="overflow-hidden rounded-lg border border-border bg-surface shadow-1">
        {batches.map((b) => (
          <BatchRow key={b.id} batch={b} />
        ))}
      </ul>
    </section>
  );
}

function BatchRow({ batch }: { batch: HistoryBatch }) {
  const intl = useIntl();
  const feedback = useFeedback();
  const recovery = useRecovery();
  const [open, setOpen] = useState(false);
  const detailsId = useId();
  const { icon: Icon, color } = ICONS[batch.source] ?? ICONS.undo!;
  const left = leftOut(batch);
  const interrupted = batch.status === "interrupted";
  const id = batch.id ?? 0;

  return (
    <li className="border-t border-border px-[14px] py-3 first:border-t-0">
      <div className="grid grid-cols-[auto_1fr_auto] items-center gap-3">
        <span className={`grid h-[30px] w-[30px] place-items-center rounded-full ${color}`} aria-hidden="true">
          <Icon size={15} strokeWidth={1.9} />
        </span>
        <div className="min-w-0">
          <b className="font-semibold">
            <FormattedMessage id="history.title" values={{ source: batch.source, count: (interrupted ? batch.op_count : batch.done) ?? 0, trash: trashName(intl, currentOs()) }} />
          </b>
          <div className="text-[13px] text-muted">
            {intl.formatTime(batch.created_at ?? 0, { hour: "2-digit", minute: "2-digit" })}
            {" · "}
            <FormattedMessage id="history.source" values={{ source: batch.source }} />
            {(batch.bytes ?? 0) > 0 && <> · <span className="font-mono">{formatBytes(intl, batch.bytes ?? 0)}</span></>}
            {batch.status !== "completed" && (
              <>
                {" · "}
                <FormattedMessage id="history.status" values={{ status: batch.status }} />
              </>
            )}
            {left > 0 && (
              <>
                {" · "}
                <FormattedMessage id="history.leftOut" values={{ count: left }} />
              </>
            )}
          </div>
        </div>
        <div className="flex flex-wrap justify-end gap-1.5">
          {canUndo(batch) && (
            <button type="button" disabled={feedback.busy} onClick={() => void feedback.undo(id)} className={BUTTON_SM}>
              <Undo2 size={14} strokeWidth={1.9} aria-hidden="true" />
              <FormattedMessage id="history.undo" />
            </button>
          )}
          {interrupted && batch.source !== "undo" && (
            <>
              <button type="button" disabled={recovery.working} onClick={() => void recovery.resume(batch)} className={BUTTON_SM_PRIMARY}>
                <FormattedMessage id="recovery.resume" />
              </button>
              <button type="button" disabled={recovery.working} onClick={() => void recovery.rollBack(batch)} className={BUTTON_SM}>
                <FormattedMessage id="recovery.rollBack" />
              </button>
            </>
          )}
          {left > 0 && !interrupted && (
            <button type="button" onClick={() => feedback.showSkipped(id)} className={BUTTON_SM}>
              <FormattedMessage id="skipped.show" />
            </button>
          )}
          <button
            type="button"
            aria-expanded={open}
            aria-controls={detailsId}
            onClick={() => setOpen((o) => !o)}
            className={BUTTON_SM}
          >
            <ChevronRight size={14} strokeWidth={1.9} aria-hidden="true" className={open ? "rotate-90" : ""} />
            <FormattedMessage id="history.details" />
          </button>
        </div>
      </div>
      <div id={detailsId} hidden={!open}>
        {open && <Entries batch={batch} />}
      </div>
    </li>
  );
}

function Entries({ batch }: { batch: HistoryBatch }) {
  const feedback = useFeedback();
  const id = batch.id ?? 0;
  const entries = useQuery({
    queryKey: ["history", "entries", id],
    queryFn: async () => {
      const result = await commands.historyEntries(id);
      if (result.status === "error") throw new HistoryError(result.error.code);
      return result.data;
    },
  });
  if (entries.isError) {
    return (
      <Notice kind="error">
        <FormattedMessage id="history.error.load" />
      </Notice>
    );
  }
  if (!entries.data) {
    return (
      <p role="status" className="mt-2 text-muted">
        <FormattedMessage id="history.loading" />
      </p>
    );
  }
  const undoable = canUndo(batch);
  return (
    <ul className="mt-2 grid gap-1 ps-[42px]">
      {entries.data.map((e) => (
        <EntryRow key={e.id} entry={e} onUndo={undoable && e.status === "done" ? () => void feedback.undo(id, [e.operation]) : undefined} busy={feedback.busy} />
      ))}
    </ul>
  );
}

function EntryRow({ entry, onUndo, busy }: { entry: HistoryEntry; onUndo?: () => void; busy: boolean }) {
  const intl = useIntl();
  return (
    <li className="flex items-center gap-3 text-[13px]">
      <span className="min-w-0 flex-1 truncate">
        <span className="font-mono">{entry.name}</span>
        {entry.new_name && (
          <>
            {" → "}
            <span className="font-mono">{entry.new_name}</span>
          </>
        )}
      </span>
      <span className={entry.status === "done" ? "text-muted" : "text-comb"}>
        {entry.error_code ? (
          <FormattedMessage id={applyErrorKey(entry.error_code)} />
        ) : (
          <FormattedMessage id="history.entry.status" values={{ status: entry.status }} />
        )}
      </span>
      {onUndo && (
        <button
          type="button"
          disabled={busy}
          onClick={onUndo}
          aria-label={intl.formatMessage({ id: "history.undoEntry" }, { name: entry.new_name ?? entry.name })}
          className={BUTTON_SM}
        >
          <Undo2 size={14} strokeWidth={1.9} aria-hidden="true" />
          <FormattedMessage id="history.undo" />
        </button>
      )}
    </li>
  );
}
