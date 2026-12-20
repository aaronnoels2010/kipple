// SPDX-License-Identifier: GPL-3.0-or-later
import * as Dialog from "@radix-ui/react-dialog";
import { useQuery } from "@tanstack/react-query";
import { FormattedMessage } from "react-intl";

import { commands, type UndoSkipView } from "../../bindings";
import { BUTTON_SM, BUTTON_SM_PRIMARY } from "../../components/Banner";
import { Modal } from "../../components/Modal";
import { Notice } from "../../components/Notice";
import { applyErrorKey, undoSkipKey } from "../plans/codes";
import { useFeedback } from "./FeedbackProvider";

/** File names listed per reason; the rest are counted. */
const MAX_NAMES = 50;

interface Group {
  key: string;
  label: string;
  names: { id: number; name: string }[];
}

/** What an Undo left alone, grouped by reason. */
function undoGroups(skips: UndoSkipView[]): Group[] {
  const groups = new Map<string, Group>();
  for (const skip of skips) {
    const group = groups.get(skip.code) ?? { key: skip.code, label: undoSkipKey(skip.code), names: [] };
    group.names.push({ id: skip.operation, name: skip.name });
    groups.set(skip.code, group);
  }
  return [...groups.values()];
}

/** "Show files": what a batch skipped or failed, grouped by reason, with Retry when trying again
 * can help (K-4.9's `batches_skipped`); or, with `undoSkips`, what an Undo couldn't put back. */
export function SkippedDialog({
  batchId,
  undoSkips,
  onClose,
}: {
  batchId: number | null;
  undoSkips: UndoSkipView[] | null;
  onClose: () => void;
}) {
  const feedback = useFeedback();
  const groups = useQuery({
    queryKey: ["history", "skipped", batchId],
    enabled: batchId !== null && !undoSkips,
    queryFn: async () => {
      const result = await commands.batchesSkipped(batchId!);
      if (result.status === "error") throw new Error(result.error.code);
      return result.data;
    },
  });
  const retryable = !undoSkips && (groups.data?.some((g) => g.retryable) ?? false);
  const shown: Group[] | undefined = undoSkips
    ? undoGroups(undoSkips)
    : groups.data?.map((g) => ({ key: g.code, label: applyErrorKey(g.code), names: g.entries.map((e) => ({ id: e.operation, name: e.name })) }));

  return (
    <Modal open={batchId !== null || undoSkips !== null} onOpenChange={(open) => !open && onClose()} width={520} aria-describedby={undefined}>
      <Dialog.Title className="mb-3 font-display text-[18px] font-semibold">
        <FormattedMessage id="skipped.title" />
      </Dialog.Title>
      {!undoSkips && groups.isError && (
        <Notice kind="error">
          <FormattedMessage id="history.error.load" />
        </Notice>
      )}
      {shown?.length === 0 && (
        <p className="text-muted">
          <FormattedMessage id="skipped.none" />
        </p>
      )}
      <div className="grid gap-3">
        {shown?.map((group) => (
          <section key={group.key} className="rounded-md border border-border px-3 py-2">
            <h3 className="font-semibold">
              <FormattedMessage id="skipped.group" values={{ count: group.names.length, reason: <FormattedMessage id={group.label} /> }} />
            </h3>
            <ul className="mt-1 grid gap-0.5 text-[13px]">
              {group.names.slice(0, MAX_NAMES).map((entry) => (
                <li key={entry.id} className="truncate font-mono">
                  {entry.name}
                </li>
              ))}
            </ul>
            {group.names.length > MAX_NAMES && (
              <p className="mt-1 text-[13px] text-muted">
                <FormattedMessage id="skipped.more" values={{ count: group.names.length - MAX_NAMES }} />
              </p>
            )}
          </section>
        ))}
      </div>
      <div className="mt-4 flex justify-end gap-2">
        <Dialog.Close className={BUTTON_SM}>
          <FormattedMessage id="skipped.close" />
        </Dialog.Close>
        {retryable && batchId !== null && (
          <button type="button" disabled={feedback.busy} onClick={() => void feedback.retry(batchId)} className={BUTTON_SM_PRIMARY}>
            <FormattedMessage id="skipped.retry" />
          </button>
        )}
      </div>
    </Modal>
  );
}
