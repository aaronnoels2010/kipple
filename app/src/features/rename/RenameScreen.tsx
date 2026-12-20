// SPDX-License-Identifier: GPL-3.0-or-later
import { Plus } from "lucide-react";
import { useCallback, useMemo, useRef, useState } from "react";
import { FormattedMessage, useIntl } from "react-intl";

import { EmptyState } from "../../components/EmptyState";
import { Modal } from "../../components/Modal";
import type { StepView } from "../../bindings";
import { BackendError } from "../browse/useItems";
import { errorKey, STEP_LABEL } from "./messages";
import { type BuilderType, type Draft, move, newStep, STEP_TYPES, withKey } from "./model";
import { PresetsBar } from "./PresetsBar";
import { PreviewTable } from "./PreviewTable";
import { StepCard } from "./StepEditor";
import { usePlans } from "./usePlans";
import { useRenamePreview } from "./useRenamePreview";

/** Batch rename (K-6.3): a pipeline of steps over the Items sent from Browse, with a live
 * before → after table. Nothing changes until Apply; skipped rows keep their names. */
export function RenameScreen({ itemIds }: { itemIds: number[] }) {
  const intl = useIntl();
  const [drafts, setDrafts] = useState<Draft[]>([]);
  const dragged = useRef<number | undefined>(undefined);
  const steps = useMemo(() => drafts.map((d) => d.step), [drafts]);
  const preview = useRenamePreview(itemIds, steps);
  const plans = usePlans();

  const replaceStep = useCallback(
    (index: number, step: StepView) => setDrafts((list) => list.map((d, i) => (i === index ? { ...d, step } : d))),
    [],
  );
  const load = useCallback((loaded: StepView[]) => setDrafts(loaded.map(withKey)), []);

  if (itemIds.length === 0) {
    return (
      <div className="grid flex-1 place-content-center">
        <EmptyState hen="nesting" title={<FormattedMessage id="empty.rename.title" />} body={<FormattedMessage id="empty.rename.body" />} />
      </div>
    );
  }

  const data = preview.data;
  const stepErrors = new Map(data?.step_errors.map((e) => [e.index, e.code]));
  const apply = data?.apply_count ?? 0;
  const skip = data?.skip_count ?? 0;
  // Only a preview of these very steps, fetched since the last apply, may be applied.
  const canApply = preview.current && apply > 0 && stepErrors.size === 0 && !plans.busy;
  const previewError = preview.error instanceof BackendError ? preview.error.code : preview.error ? "unknown" : undefined;
  const errorCode = plans.error ?? previewError;

  return (
    <div className="flex min-h-0 flex-1 flex-col gap-4">
      <PresetsBar steps={steps} onLoad={load} />
      <div className="grid min-h-0 flex-1 grid-cols-[minmax(320px,2fr)_3fr] gap-4">
        <section aria-label={intl.formatMessage({ id: "rename.steps.label" })} className="flex min-h-0 flex-col gap-3 overflow-auto">
          <ol className="flex flex-col gap-3">
            {drafts.map((d, i) => (
              <StepCard
                key={d.key}
                step={d.step}
                index={i}
                count={drafts.length}
                error={stepErrors.get(i)}
                onChange={(s) => replaceStep(i, s)}
                onRemove={() => setDrafts((list) => list.filter((x) => x.key !== d.key))}
                onMove={(to) => setDrafts((list) => move(list, i, to))}
                onDragStart={() => {
                  dragged.current = i;
                }}
                onDrop={() => {
                  const from = dragged.current;
                  dragged.current = undefined;
                  if (from !== undefined) setDrafts((list) => move(list, from, i));
                }}
              />
            ))}
          </ol>
          {drafts.length === 0 && (
            <p className="text-muted">
              <FormattedMessage id="rename.steps.empty" />
            </p>
          )}
          <label className="flex items-center gap-2 text-[13px] font-semibold text-muted">
            <Plus size={15} strokeWidth={1.9} aria-hidden="true" />
            <select
              aria-label={intl.formatMessage({ id: "rename.steps.add" })}
              className="h-[32px] rounded-md border border-border bg-surface px-2 font-normal text-text"
              value=""
              onChange={(e) => {
                const type = e.target.value as BuilderType;
                if (type) setDrafts((list) => [...list, withKey(newStep(type))]);
              }}
            >
              <option value="">{intl.formatMessage({ id: "rename.steps.add" })}</option>
              {STEP_TYPES.map((t) => (
                <option key={t} value={t}>
                  {intl.formatMessage({ id: STEP_LABEL[t]! })}
                </option>
              ))}
            </select>
          </label>
        </section>
        <div className="flex min-h-0 flex-col gap-2">
          {data ? <PreviewTable rows={data.rows} /> : <p className="text-muted">…</p>}
        </div>
      </div>
      {errorCode && (
        <p role="alert" className="rounded-md bg-comb-soft px-3 py-2 text-comb">
          <FormattedMessage id={errorKey(errorCode)} />
        </p>
      )}
      {plans.report && (
        <p role="status" className="rounded-md bg-sage-soft px-3 py-2 text-sage">
          <FormattedMessage
            id="rename.done"
            values={{ done: plans.report.done ?? 0, failed: plans.report.failed ?? 0, skipped: plans.report.skipped ?? 0 }}
          />
        </p>
      )}
      <div role="toolbar" aria-label={intl.formatMessage({ id: "rename.actions" })} className="flex items-center gap-3">
        <p className="me-auto font-semibold" aria-live="polite">
          <FormattedMessage id="rename.summary" values={{ apply, skip }} />
        </p>
        <button
          type="button"
          // Not `disabled`: after a rename there is nothing left to apply, and the focus stays here
          // instead of being lost to the page (K-8.5).
          aria-disabled={!canApply}
          onClick={() => canApply && void plans.rename(itemIds, steps, apply)}
          className="inline-flex h-[34px] items-center rounded-md bg-yolk px-4 font-semibold text-on-yolk shadow-1 hover:bg-yolk-hover aria-disabled:opacity-50"
        >
          <FormattedMessage id={plans.busy ? "rename.applying" : "rename.apply"} />
        </button>
      </div>
      <Modal open={plans.pending !== undefined} onOpenChange={(open) => !open && plans.cancel()} width={440}>
        <h2 className="mb-2 font-display text-[18px] font-semibold">
          <FormattedMessage id="rename.confirm.title" />
        </h2>
        <p className="mb-4 text-muted">
          <FormattedMessage id="rename.confirm.body" values={{ count: plans.pending?.ops ?? 0 }} />
        </p>
        <div className="flex justify-end gap-2">
          <button type="button" onClick={plans.cancel} className="h-[34px] rounded-md border border-border bg-surface px-3 font-semibold hover:bg-surface-2">
            <FormattedMessage id="rename.confirm.cancel" />
          </button>
          <button type="button" onClick={() => void plans.confirm()} className="h-[34px] rounded-md bg-yolk px-4 font-semibold text-on-yolk hover:bg-yolk-hover">
            <FormattedMessage id="rename.confirm.go" />
          </button>
        </div>
      </Modal>
    </div>
  );
}
