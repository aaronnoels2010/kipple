// SPDX-License-Identifier: GPL-3.0-or-later
import { useState } from "react";
import { FormattedMessage, useIntl } from "react-intl";

import { Modal } from "../../components/Modal";
import type { PresetView, StepView } from "../../bindings";
import { BackendError } from "../browse/useItems";
import { presetErrorKey, presetNameKey } from "./messages";
import { usePresets } from "./usePresets";

const BUTTON =
  "inline-flex h-[32px] items-center rounded-md border border-border bg-surface px-3 font-semibold shadow-1 hover:bg-surface-2 disabled:opacity-50";

/** Load a preset into the pipeline, save the pipeline as one, delete one of your own. */
export function PresetsBar({ steps, onLoad }: { steps: StepView[]; onLoad: (steps: StepView[]) => void }) {
  const intl = useIntl();
  const { presets, save, remove } = usePresets();
  const [selected, setSelected] = useState("");
  const [name, setName] = useState("");
  const [confirming, setConfirming] = useState(false);
  const chosen: PresetView | undefined = presets.find((p) => p.id === selected);
  const failure = save.error ?? remove.error;
  const label = (p: PresetView) => {
    const key = p.builtin ? presetNameKey(p.id) : undefined;
    return key ? intl.formatMessage({ id: key }) : (p.name ?? p.id);
  };

  return (
    <section aria-label={intl.formatMessage({ id: "rename.preset.label" })} className="flex flex-wrap items-end gap-3">
      <label className="flex flex-col gap-1 text-[12px] font-semibold text-muted">
        <FormattedMessage id="rename.preset.label" />
        <select
          className="h-[32px] min-w-[180px] rounded-md border border-border bg-surface px-2 font-normal text-text"
          value={selected}
          onChange={(e) => {
            setSelected(e.target.value);
            const preset = presets.find((p) => p.id === e.target.value);
            if (preset) onLoad(preset.steps);
          }}
        >
          <option value="">{intl.formatMessage({ id: "rename.preset.none" })}</option>
          {presets.map((p) => (
            <option key={p.id} value={p.id}>
              {label(p)}
            </option>
          ))}
        </select>
      </label>
      {chosen && !chosen.builtin && (
        <button type="button" className={BUTTON} onClick={() => setConfirming(true)}>
          <FormattedMessage id="rename.preset.delete" />
        </button>
      )}
      <Modal open={confirming && chosen !== undefined} onOpenChange={setConfirming} width={400}>
        <h2 className="mb-2 font-display text-[18px] font-semibold">
          <FormattedMessage id="rename.preset.deleteConfirm.title" />
        </h2>
        <p className="mb-4 text-muted">
          <FormattedMessage id="rename.preset.deleteConfirm.body" values={{ name: chosen ? label(chosen) : "" }} />
        </p>
        <div className="flex justify-end gap-2">
          <button type="button" onClick={() => setConfirming(false)} className={BUTTON}>
            <FormattedMessage id="rename.confirm.cancel" />
          </button>
          <button
            type="button"
            onClick={() => {
              setConfirming(false);
              if (chosen) remove.mutate(chosen.id, { onSuccess: () => setSelected("") });
            }}
            className="h-[32px] rounded-md bg-comb px-3 font-semibold text-on-comb hover:bg-comb-hover"
          >
            <FormattedMessage id="rename.preset.deleteConfirm.go" />
          </button>
        </div>
      </Modal>
      <label className="flex flex-col gap-1 text-[12px] font-semibold text-muted">
        <FormattedMessage id="rename.preset.name" />
        <input
          className="h-[32px] w-[180px] rounded-md border border-border bg-surface px-2 font-normal text-text"
          value={name}
          // The backend's limit is 64 characters (Rust `chars`); `maxLength` counts UTF-16 units,
          // so an emoji counts twice here: never more than Rust allows, sometimes a little less.
          maxLength={64}
          onChange={(e) => setName(e.target.value)}
        />
      </label>
      <button
        type="button"
        className={BUTTON}
        disabled={name.trim() === "" || steps.length === 0}
        onClick={() => save.mutate({ name, steps }, { onSuccess: (p) => setSelected(p.id) })}
      >
        <FormattedMessage id="rename.preset.save" />
      </button>
      {failure instanceof BackendError && (
        <p role="alert" className="self-center text-[13px] text-comb">
          <FormattedMessage id={presetErrorKey(failure.code)} />
        </p>
      )}
    </section>
  );
}
