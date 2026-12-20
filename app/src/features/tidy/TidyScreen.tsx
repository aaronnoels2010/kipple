// SPDX-License-Identifier: GPL-3.0-or-later
import { useId, useState } from "react";
import { FormattedMessage, useIntl } from "react-intl";

import { EmptyState } from "../../components/EmptyState";
import { locationName } from "../browse/format";
import { useLocations } from "../browse/useLocations";
import { PRESETS, type PresetInfo, SKIP_KEYS } from "./model";
import { TidyTree } from "./TidyTree";
import { type TidyPhase, useTidy } from "./useTidy";

const BUTTON = "inline-flex h-[34px] items-center gap-2 rounded-md border px-3 font-semibold shadow-1";
const PRIMARY = `${BUTTON} border-transparent bg-yolk text-on-yolk hover:bg-yolk-hover disabled:opacity-50`;
const SECONDARY = `${BUTTON} border-border bg-surface hover:bg-surface-2`;

/** The Tidy screen (DESIGN.md §9): preset cards, a folder-tree preview of the result and the
 * dry-run summary. Choosing a preset only makes a plan; nothing moves until "Move". */
export function TidyScreen() {
  const intl = useIntl();
  const locations = useLocations();
  const { phase, preview, discard, apply } = useTidy();
  const [preset, setPreset] = useState<PresetInfo["id"] | null>(null);
  const [chosen, setChosen] = useState<number | null>(null);
  const labelId = useId();

  if (!locations.data) return null;
  const usable = locations.data.filter((l) => l.enabled && l.online);
  if (usable.length === 0) {
    return (
      <div className="grid flex-1 place-content-center">
        <EmptyState hen="nesting" title={<FormattedMessage id="empty.browse.title" />} body={<FormattedMessage id="empty.browse.body" />} />
      </div>
    );
  }
  const busy = phase.kind === "previewing" || phase.kind === "applying";

  /** The Location to run on: the user's pick, or the usual one for the preset, or the first. */
  const locationFor = (id: PresetInfo["id"], pick: number | null) => {
    if (pick !== null && usable.some((l) => l.id === pick)) return pick;
    const usual = PRESETS.find((p) => p.id === id)?.usualKind;
    return (usable.find((l) => l.kind === usual) ?? usable[0])?.id ?? null;
  };
  const run = (id: PresetInfo["id"], pick: number | null) => {
    const location = locationFor(id, pick);
    setPreset(id);
    setChosen(location);
    if (location !== null) void preview(id, location);
  };

  return (
    <div className="flex min-h-0 flex-1 flex-col gap-4">
      <p className="text-muted">
        <FormattedMessage id="tidy.intro" />
      </p>
      <div className="flex flex-wrap items-center gap-2">
        <label htmlFor={`${labelId}-folder`} className="font-semibold">
          <FormattedMessage id="tidy.location" />
        </label>
        <select
          id={`${labelId}-folder`}
          disabled={busy}
          value={chosen ?? usable[0]?.id ?? ""}
          onChange={(e) => (preset ? run(preset, Number(e.target.value)) : setChosen(Number(e.target.value)))}
          className="h-[34px] rounded-md border border-border bg-surface px-2"
        >
          {usable.map((l) => (
            <option key={l.id} value={l.id}>
              {locationName(l)}
            </option>
          ))}
        </select>
      </div>
      <div role="radiogroup" aria-label={intl.formatMessage({ id: "tidy.presets" })} className="grid gap-3 [grid-template-columns:repeat(auto-fit,minmax(220px,1fr))]">
        {PRESETS.map(({ id, icon: Icon, title, body }) => {
          const selected = preset === id;
          return (
            <button
              key={id}
              type="button"
              role="radio"
              aria-checked={selected}
              disabled={busy}
              onClick={() => run(id, chosen)}
              className={`grid gap-1 rounded-lg border p-4 text-start shadow-1 transition-colors disabled:opacity-60 ${
                selected ? "border-yolk bg-surface" : "border-border bg-surface hover:bg-surface-2"
              }`}
            >
              <span className="flex items-center gap-2 font-semibold">
                <Icon size={17} strokeWidth={1.9} aria-hidden="true" className="text-yolk-ink" />
                <FormattedMessage id={title} />
              </span>
              <span className="text-muted">
                <FormattedMessage id={body} />
              </span>
            </button>
          );
        })}
      </div>
      <Result phase={phase} onApply={apply} onDiscard={discard} />
    </div>
  );
}

function Result({ phase, onApply, onDiscard }: { phase: TidyPhase; onApply: (confirmed: boolean) => void; onDiscard: () => void }) {
  switch (phase.kind) {
    case "idle":
      return null;
    case "previewing":
      return (
        <p role="status" className="text-muted">
          <FormattedMessage id="tidy.loading" />
        </p>
      );
    case "failed":
      return (
        <p role="alert" className="rounded-md bg-comb-soft px-3 py-2 text-comb">
          <FormattedMessage id={phase.error.id} values={phase.error.values} />
        </p>
      );
    case "done": {
      const { report } = phase;
      const clean = report.status === "completed";
      return (
        <div className="flex flex-wrap items-center gap-3">
          <p role="status" className="rounded-md bg-surface-2 px-3 py-2">
            <FormattedMessage
              id={clean ? "tidy.done" : "tidy.partial"}
              values={{ done: report.done ?? 0, skipped: report.skipped ?? 0, failed: report.failed ?? 0 }}
            />
          </p>
          <button type="button" onClick={onDiscard} className={SECONDARY}>
            <FormattedMessage id="tidy.again" />
          </button>
        </div>
      );
    }
    case "ready":
    case "applying":
      return <Preview phase={phase} onApply={onApply} onDiscard={onDiscard} />;
  }
}

function Preview({
  phase,
  onApply,
  onDiscard,
}: {
  phase: Extract<TidyPhase, { kind: "ready" | "applying" }>;
  onApply: (confirmed: boolean) => void;
  onDiscard: () => void;
}) {
  const intl = useIntl();
  const { preview } = phase;
  const applying = phase.kind === "applying";
  const blocking = preview.plan?.issues.filter((i) => i.severity === "blocking").length ?? 0;
  const progress = applying ? phase.progress : null;
  return (
    <div className="flex min-h-0 flex-1 flex-col gap-3">
      {preview.plan ? (
        <>
          <p role="status">
            <FormattedMessage id="tidy.summary" values={{ files: preview.moves, folders: preview.folders.length }} />
          </p>
          <TidyTree folders={preview.folders} />
          {blocking > 0 && (
            <p role="alert" className="rounded-md bg-comb-soft px-3 py-2 text-comb">
              <FormattedMessage id="tidy.blocking" values={{ count: blocking }} />
            </p>
          )}
          {phase.kind === "ready" && phase.confirm && (
            <p role="alert" className="rounded-md bg-comb-soft px-3 py-2 text-comb">
              <FormattedMessage id="plan.error.planNeedsConfirmation" values={phase.confirm.params} />
            </p>
          )}
          {applying && (
            <div role="status" className="flex items-center gap-3">
              <progress
                aria-label={intl.formatMessage({ id: "tidy.applying" })}
                className="h-2 w-48"
                max={progress?.ops_total ?? 1}
                value={progress?.ops_done ?? 0}
              />
              <span className="text-muted">
                <FormattedMessage id="tidy.applying" />{" "}
                {progress && <FormattedMessage id="tidy.progress" values={{ done: progress.ops_done ?? 0, total: progress.ops_total ?? 0 }} />}
              </span>
            </div>
          )}
          <div className="flex gap-2">
            <button type="button" disabled={applying || blocking > 0} onClick={() => onApply(phase.kind === "ready" && phase.confirm !== null)} className={PRIMARY}>
              {phase.kind === "ready" && phase.confirm ? (
                <FormattedMessage id="tidy.confirm" />
              ) : (
                <FormattedMessage id="tidy.apply" values={{ count: preview.moves }} />
              )}
            </button>
            <button type="button" disabled={applying} onClick={onDiscard} className={SECONDARY}>
              <FormattedMessage id="tidy.discard" />
            </button>
          </div>
        </>
      ) : (
        <p role="status" className="text-muted">
          <FormattedMessage id="tidy.nothing" />
        </p>
      )}
      {preview.skipped.length > 0 && (
        <details className="rounded-lg border border-border bg-surface px-3 py-2">
          <summary className="cursor-pointer font-semibold">
            <FormattedMessage id="tidy.skipped.title" />
          </summary>
          <ul className="mt-2 grid gap-2">
            {preview.skipped.map((skip) => (
              <li key={skip.code}>
                <FormattedMessage id={SKIP_KEYS[skip.code] ?? "tidy.error.failed"} values={{ count: skip.count }} />
                <span className="block truncate text-muted">{skip.names.join(", ")}</span>
              </li>
            ))}
          </ul>
        </details>
      )}
    </div>
  );
}
