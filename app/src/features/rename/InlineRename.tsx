// SPDX-License-Identifier: GPL-3.0-or-later
import { useEffect, useMemo, useRef, useState } from "react";
import { FormattedMessage, useIntl } from "react-intl";

import type { ItemView, StepView } from "../../bindings";
import { errorKey } from "./messages";
import { useIssueText } from "./PreviewTable";
import { usePlans } from "./usePlans";
import { useRenamePreview } from "./useRenamePreview";

/** Where the extension starts, like the engine: after the last dot, unless the dot is first or last.
 * Folders and bundles have none. Pinned to the engine's rule by the same cases on both sides
 * (`the_extension_rule_the_inline_rename_mirrors` in kipple-core, `splitName` in model.test.ts). */
export function splitName(item: Pick<ItemView, "name" | "kind">): { stem: string; ext: string } {
  const dot = item.name.lastIndexOf(".");
  if ((item.kind !== "file" && item.kind !== "symlink") || dot <= 0 || dot === item.name.length - 1) {
    return { stem: item.name, ext: "" };
  }
  return { stem: item.name.slice(0, dot), ext: item.name.slice(dot) };
}

/** Rename one Item in place (K-6.5), opened with F2. Only the name before the extension is edited,
 * so the extension is protected. The same Rust engine checks the new name as you type (the naming
 * rules of the volume, a clash with a neighbour) and the same plan path applies it. */
export function InlineRename({ item, onClose }: { item: ItemView; onClose: () => void }) {
  const intl = useIntl();
  const { stem, ext } = splitName(item);
  const [text, setText] = useState(stem);
  const input = useRef<HTMLInputElement>(null);
  const steps = useMemo<StepView[]>(() => [{ type: "set", text, scope: "stem" }], [text]);
  const preview = useRenamePreview([item.id], steps);
  const plans = usePlans();
  const issueText = useIssueText();
  const row = preview.data?.rows[0];
  const issues = row?.issues ?? [];
  const changed = text !== stem;
  // The row must be the engine's check of this very text: the preview keeps the last answer
  // on screen while the next one loads.
  const checked = row !== undefined && row.new_name.normalize("NFC") === (text + ext).normalize("NFC");
  const valid = changed && checked && row.changed && issues.length === 0 && !plans.busy;
  const report = plans.report;
  const succeeded = report !== undefined && (report.done ?? 0) > 0 && !report.failed;

  useEffect(() => {
    input.current?.focus();
    input.current?.select();
  }, []);
  useEffect(() => {
    if (succeeded) onClose();
  }, [succeeded, onClose]);

  return (
    <form
      aria-label={intl.formatMessage({ id: "rename.inline.label" })}
      onSubmit={(e) => {
        e.preventDefault();
        if (valid) void plans.rename([item.id], steps, 1);
      }}
      onKeyDown={(e) => {
        if (e.key === "Escape") {
          e.stopPropagation();
          onClose();
        }
      }}
      className="flex flex-wrap items-center gap-2 rounded-lg border border-border bg-surface px-3 py-2 shadow-1"
    >
      <span className="font-semibold">
        <FormattedMessage id="rename.inline.label" />
      </span>
      <input
        ref={input}
        value={text}
        onChange={(e) => setText(e.target.value)}
        aria-invalid={issues.length > 0}
        aria-label={intl.formatMessage({ id: "rename.inline.name" })}
        className="h-[32px] min-w-[220px] flex-1 rounded-md border border-border bg-bg px-2 text-text"
      />
      {ext && <span className="text-muted">{ext}</span>}
      <button type="submit" disabled={!valid} className="h-[32px] rounded-md bg-yolk px-3 font-semibold text-on-yolk hover:bg-yolk-hover disabled:opacity-50">
        <FormattedMessage id="rename.inline.save" />
      </button>
      <button type="button" onClick={onClose} className="h-[32px] rounded-md border border-border bg-surface px-3 font-semibold hover:bg-surface-2">
        <FormattedMessage id="rename.confirm.cancel" />
      </button>
      {changed && issues.length > 0 && (
        <p role="alert" className="basis-full text-[13px] text-comb">
          {issues.map(issueText).join(" ")}
        </p>
      )}
      {report && !succeeded && (
        <p role="alert" className="basis-full text-[13px] text-comb">
          <FormattedMessage id="rename.done" values={{ done: report.done ?? 0, failed: report.failed ?? 0, skipped: report.skipped ?? 0 }} />
        </p>
      )}
      {plans.error && (
        <p role="alert" className="basis-full text-[13px] text-comb">
          <FormattedMessage id={errorKey(plans.error)} />
        </p>
      )}
    </form>
  );
}
