// SPDX-License-Identifier: GPL-3.0-or-later
import { ArrowDown, ArrowUp, GripVertical, X } from "lucide-react";
import type { ReactNode } from "react";
import { FormattedMessage, useIntl } from "react-intl";

import type { StepView } from "../../bindings";
import { CASE_LABEL, NORMALISE_LABEL, POSITION_LABEL, SCOPE_LABEL, SOURCE_LABEL, STEP_LABEL, stepErrorKey } from "./messages";

const INPUT =
  "h-[32px] min-w-0 rounded-md border border-border bg-surface px-2 text-text focus-visible:outline-offset-1";

function Field({ label, children }: { label: string; children: ReactNode }) {
  return (
    <label className="flex flex-col gap-1 text-[12px] font-semibold text-muted">
      <FormattedMessage id={label} />
      {children}
    </label>
  );
}

function Text({ label, value, onChange }: { label: string; value: string; onChange: (v: string) => void }) {
  return (
    <Field label={label}>
      <input className={`${INPUT} font-normal`} value={value} onChange={(e) => onChange(e.target.value)} />
    </Field>
  );
}

function Num({ label, value, min, max, onChange }: { label: string; value: number; min: number; max: number; onChange: (v: number) => void }) {
  return (
    <Field label={label}>
      <input
        type="number"
        className={`${INPUT} w-[84px] font-normal`}
        value={value}
        min={min}
        max={max}
        onChange={(e) => onChange(Math.min(max, Math.max(min, Math.trunc(Number(e.target.value) || 0))))}
      />
    </Field>
  );
}

function Choice<T extends string>({
  label,
  value,
  options,
  onChange,
}: {
  label: string;
  value: T;
  /** Each option with its locale key. */
  options: Readonly<Record<T, string>>;
  onChange: (v: T) => void;
}) {
  const intl = useIntl();
  return (
    <Field label={label}>
      <select className={`${INPUT} font-normal`} value={value} onChange={(e) => onChange(e.target.value as T)}>
        {(Object.keys(options) as T[]).map((o) => (
          <option key={o} value={o}>
            {intl.formatMessage({ id: options[o] })}
          </option>
        ))}
      </select>
    </Field>
  );
}

function Check({ label, value, onChange }: { label: string; value: boolean; onChange: (v: boolean) => void }) {
  return (
    <label className="flex items-center gap-2 self-end pb-[6px] text-[13px]">
      <input type="checkbox" checked={value} onChange={(e) => onChange(e.target.checked)} />
      <FormattedMessage id={label} />
    </label>
  );
}


/** The fields of one step. Only the builder's steps are editable; `set` belongs to the inline rename. */
function Fields({ step, onChange }: { step: StepView; onChange: (s: StepView) => void }) {
  switch (step.type) {
    case "replace":
      return (
        <>
          <Text label="rename.field.find" value={step.find} onChange={(find) => onChange({ ...step, find })} />
          <Text label="rename.field.with" value={step.with} onChange={(w) => onChange({ ...step, with: w })} />
          <Check label="rename.field.regex" value={step.regex ?? false} onChange={(regex) => onChange({ ...step, regex })} />
          <Check label="rename.field.matchCase" value={step.match_case ?? false} onChange={(match_case) => onChange({ ...step, match_case })} />
          <Choice label="rename.field.scope" options={SCOPE_LABEL} value={step.scope ?? "stem"} onChange={(scope) => onChange({ ...step, scope })} />
        </>
      );
    case "remove":
      return (
        <>
          <Text label="rename.field.chars" value={step.chars} onChange={(chars) => onChange({ ...step, chars })} />
          <Choice label="rename.field.scope" options={SCOPE_LABEL} value={step.scope ?? "stem"} onChange={(scope) => onChange({ ...step, scope })} />
        </>
      );
    case "prefix":
    case "suffix":
      return <Text label="rename.field.text" value={step.text} onChange={(text) => onChange({ ...step, text })} />;
    case "sequence":
      return (
        <>
          <Num label="rename.field.start" value={step.start} min={0} max={1_000_000_000} onChange={(start) => onChange({ ...step, start })} />
          <Num label="rename.field.by" value={step.by} min={0} max={1_000_000} onChange={(by) => onChange({ ...step, by })} />
          <Num label="rename.field.digits" value={step.digits} min={0} max={12} onChange={(digits) => onChange({ ...step, digits })} />
          <Choice label="rename.field.position" options={POSITION_LABEL} value={step.position ?? "end"} onChange={(position) => onChange({ ...step, position })} />
          <Text label="rename.field.separator" value={step.separator} onChange={(separator) => onChange({ ...step, separator })} />
        </>
      );
    case "case":
      return (
        <>
          <Choice label="rename.field.style" options={CASE_LABEL} value={step.style} onChange={(style) => onChange({ ...step, style })} />
          <Choice label="rename.field.scope" options={SCOPE_LABEL} value={step.scope ?? "stem"} onChange={(scope) => onChange({ ...step, scope })} />
        </>
      );
    case "date":
      return (
        <>
          <Choice label="rename.field.source" options={SOURCE_LABEL} value={step.source} onChange={(source) => onChange({ ...step, source })} />
          <Text label="rename.field.format" value={step.format} onChange={(format) => onChange({ ...step, format })} />
          <Choice label="rename.field.position" options={POSITION_LABEL} value={step.position ?? "start"} onChange={(position) => onChange({ ...step, position })} />
          <Text label="rename.field.separator" value={step.separator} onChange={(separator) => onChange({ ...step, separator })} />
        </>
      );
    case "normalise":
      return <Choice label="rename.field.mode" options={NORMALISE_LABEL} value={step.mode} onChange={(mode) => onChange({ ...step, mode })} />;
    case "extension":
      return <Text label="rename.field.to" value={step.to} onChange={(to) => onChange({ ...step, to })} />;
    case "trim":
    case "set":
      return null;
  }
}

/** One card of the pipeline: its fields, an error the engine found, and the controls to move and
 * remove it. Dragging by the handle reorders; the arrow buttons do the same from the keyboard. */
export function StepCard({
  step,
  index,
  count,
  error,
  onChange,
  onRemove,
  onMove,
  onDragStart,
  onDrop,
}: {
  step: StepView;
  index: number;
  count: number;
  /** A code from the engine (`bad_regex`…). */
  error?: string;
  onChange: (s: StepView) => void;
  onRemove: () => void;
  onMove: (to: number) => void;
  onDragStart: () => void;
  onDrop: () => void;
}) {
  const intl = useIntl();
  const button = "grid size-[28px] place-content-center rounded-md text-muted hover:bg-surface-2 disabled:opacity-40";
  return (
    <li
      onDragOver={(e) => e.preventDefault()}
      onDrop={(e) => {
        e.preventDefault();
        onDrop();
      }}
      className={`flex flex-col gap-2 rounded-lg border bg-surface p-3 shadow-1 ${error ? "border-comb" : "border-border"}`}
    >
      <div className="flex items-center gap-2">
        <span
          draggable
          onDragStart={(e) => {
            if (e.dataTransfer) e.dataTransfer.effectAllowed = "move";
            onDragStart();
          }}
          aria-hidden="true"
          className="cursor-grab text-muted"
        >
          <GripVertical size={16} strokeWidth={1.9} />
        </span>
        <span className="me-auto font-semibold">
          {index + 1}. <FormattedMessage id={STEP_LABEL[step.type]!} />
        </span>
        <button type="button" className={button} disabled={index === 0} onClick={() => onMove(index - 1)} aria-label={intl.formatMessage({ id: "rename.step.moveUp" })}>
          <ArrowUp size={15} strokeWidth={1.9} />
        </button>
        <button type="button" className={button} disabled={index === count - 1} onClick={() => onMove(index + 1)} aria-label={intl.formatMessage({ id: "rename.step.moveDown" })}>
          <ArrowDown size={15} strokeWidth={1.9} />
        </button>
        <button type="button" className={button} onClick={onRemove} aria-label={intl.formatMessage({ id: "rename.step.remove" })}>
          <X size={15} strokeWidth={1.9} />
        </button>
      </div>
      <div className="flex flex-wrap items-start gap-3">
        <Fields step={step} onChange={onChange} />
      </div>
      {error && (
        <p role="alert" className="text-[13px] text-comb">
          <FormattedMessage id={stepErrorKey(error)} />
        </p>
      )}
    </li>
  );
}
