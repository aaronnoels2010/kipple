// SPDX-License-Identifier: GPL-3.0-or-later
// Settings → Your data (K-8.2, K-8.3): config export and import, the diagnostics zip, and
// "Remove all Kipple data". Files are picked in native dialogs opened by Rust (ADR-0007); the
// webview never sees a path. Removing deletes Kipple's own files only, after a typed word.
import * as Dialog from "@radix-ui/react-dialog";
import { useState } from "react";
import { FormattedMessage, useIntl } from "react-intl";

import { type Coded, commands } from "../bindings";
import { Card } from "../components/Card";
import { Modal } from "../components/Modal";
import { Switch } from "../components/Switch";

/** What the backend requires; the word the user types is only the UI's extra step. */
const BACKEND_CONFIRMATION = "remove-all-kipple-data";

const ERRORS: Record<string, string> = {
  config_invalid: "data.error.configInvalid",
  config_write_failed: "data.error.writeFailed",
  config_dialog_failed: "data.error.dialogFailed",
  diagnostics_failed: "data.error.diagnosticsFailed",
  diagnostics_write_failed: "data.error.writeFailed",
  data_remove_incomplete: "data.error.removeIncomplete",
  data_remove_failed: "data.error.removeFailed",
  data_remove_not_confirmed: "data.error.removeFailed",
  settings_save_failed: "settings.error.save",
};

const BUTTON =
  "inline-flex h-[34px] items-center gap-2 rounded-md border border-border bg-surface px-3.5 font-semibold shadow-1 hover:bg-surface-2 disabled:opacity-45";

type Outcome = { message: string; values?: Record<string, number> } | { error: Coded };

function RemoveDialog({ open, onOpenChange }: { open: boolean; onOpenChange: (open: boolean) => void }) {
  const intl = useIntl();
  const word = intl.formatMessage({ id: "data.remove.word" });
  const [typed, setTyped] = useState("");
  const [error, setError] = useState<Coded>();
  const [busy, setBusy] = useState(false);
  const remove = async () => {
    setBusy(true);
    setError(undefined);
    const r = await commands
      .dataRemoveAll(BACKEND_CONFIRMATION)
      .catch((): { status: "error"; error: Coded } => ({ status: "error", error: { code: "data_remove_failed", params: {} } }));
    // On success the app restarts, so there is nothing to show.
    if (r.status === "error") setError(r.error);
    setBusy(false);
  };
  return (
    <Modal
      open={open}
      onOpenChange={(next) => {
        setTyped("");
        setError(undefined);
        onOpenChange(next);
      }}
      width={440}
    >
      <Dialog.Title className="mb-2 font-semibold">
        <FormattedMessage id="data.remove.title" />
      </Dialog.Title>
      <Dialog.Description className="mb-3 text-muted">
        <FormattedMessage id="data.remove.body" />
      </Dialog.Description>
      <label className="grid gap-1">
        <span>
          <FormattedMessage id="data.remove.type" values={{ word }} />
        </span>
        <input
          value={typed}
          onChange={(e) => setTyped(e.target.value)}
          autoComplete="off"
          spellCheck={false}
          className="h-[34px] rounded-md border border-border bg-surface px-2 text-text"
        />
      </label>
      {error && (
        <p role="alert" className="mt-3 rounded-md bg-comb-soft px-3 py-2 text-comb">
          <FormattedMessage id={ERRORS[error.code] ?? "data.error.removeFailed"} />
        </p>
      )}
      <div className="mt-4 flex justify-end gap-2">
        <Dialog.Close className={BUTTON}>
          <FormattedMessage id="data.remove.cancel" />
        </Dialog.Close>
        <button
          type="button"
          onClick={remove}
          disabled={busy || typed.trim().toLowerCase() !== word.toLowerCase()}
          className={`${BUTTON} text-comb`}
        >
          <FormattedMessage id="data.remove.confirm" />
        </button>
      </div>
    </Modal>
  );
}

export function DataCard() {
  const intl = useIntl();
  const [includePaths, setIncludePaths] = useState(false);
  const [outcome, setOutcome] = useState<Outcome>();
  const [busy, setBusy] = useState(false);
  const [removing, setRemoving] = useState(false);
  const pathsLabel = intl.formatMessage({ id: "data.diagnostics.paths" });

  const run = async <T,>(
    call: () => Promise<{ status: "ok"; data: T } | { status: "error"; error: Coded }>,
    done: (data: T) => Outcome | undefined,
  ) => {
    setBusy(true);
    setOutcome(undefined);
    const r = await call().catch((): { status: "error"; error: Coded } => ({ status: "error", error: { code: "unknown", params: {} } }));
    setOutcome(r.status === "ok" ? done(r.data) : { error: r.error });
    setBusy(false);
  };

  return (
    <Card title={<FormattedMessage id="settings.data" />}>
      <p className="mb-2 font-semibold">
        <FormattedMessage id="data.config.title" />
      </p>
      <p className="mb-2 text-muted">
        <FormattedMessage id="data.config.help" />
      </p>
      <div className="flex flex-wrap gap-2">
        <button
          type="button"
          disabled={busy}
          className={BUTTON}
          onClick={() => run(() => commands.configExport(), (saved) => (saved ? { message: "data.config.exported" } : undefined))}
        >
          <FormattedMessage id="data.config.export" />
        </button>
        <button
          type="button"
          disabled={busy}
          className={BUTTON}
          onClick={() =>
            run(
              () => commands.configImport(),
              (report) => (report ? { message: "data.config.imported", values: { rules: report.rules } } : undefined),
            )
          }
        >
          <FormattedMessage id="data.config.import" />
        </button>
      </div>

      <p className="mt-5 mb-2 font-semibold">
        <FormattedMessage id="data.diagnostics.title" />
      </p>
      <p className="mb-2 text-muted">
        <FormattedMessage id="data.diagnostics.help" />
      </p>
      <div className="mb-2 flex items-center justify-between gap-3">
        <span>{pathsLabel}</span>
        <Switch label={pathsLabel} checked={includePaths} onChange={setIncludePaths} />
      </div>
      <button
        type="button"
        disabled={busy}
        className={BUTTON}
        onClick={() => run(() => commands.diagnosticsExport(includePaths), (saved) => (saved ? { message: "data.diagnostics.exported" } : undefined))}
      >
        <FormattedMessage id="data.diagnostics.export" />
      </button>

      {outcome && "error" in outcome && (
        <p role="alert" className="mt-3 rounded-md bg-comb-soft px-3 py-2 text-comb">
          <FormattedMessage id={ERRORS[outcome.error.code] ?? "data.error.unknown"} />
        </p>
      )}
      {outcome && "message" in outcome && (
        <p role="status" className="mt-3 text-muted">
          <FormattedMessage id={outcome.message} values={outcome.values} />
        </p>
      )}

      <p className="mt-5 mb-2 font-semibold">
        <FormattedMessage id="data.remove.title" />
      </p>
      <p className="mb-2 text-muted">
        <FormattedMessage id="data.remove.help" />
      </p>
      <button type="button" className={`${BUTTON} text-comb`} onClick={() => setRemoving(true)}>
        <FormattedMessage id="data.remove.open" />
      </button>
      <RemoveDialog open={removing} onOpenChange={setRemoving} />
    </Card>
  );
}
