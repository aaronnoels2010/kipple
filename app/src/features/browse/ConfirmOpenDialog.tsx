// SPDX-License-Identifier: GPL-3.0-or-later
import * as Dialog from "@radix-ui/react-dialog";
import { FormattedMessage } from "react-intl";

import type { OpenConfirmation } from "../../bindings";

const BUTTON = "inline-flex h-[34px] items-center rounded-md border px-3.5 font-semibold shadow-1";

/** Asked before a program, installer or script is opened (K-2.10). The backend decides when. */
export function ConfirmOpenDialog({
  request,
  onConfirm,
  onCancel,
}: {
  request: OpenConfirmation | undefined;
  onConfirm: () => void;
  onCancel: () => void;
}) {
  return (
    <Dialog.Root open={request !== undefined} onOpenChange={(open) => !open && onCancel()}>
      <Dialog.Portal>
        <Dialog.Overlay className="fixed inset-0 bg-bg/70 backdrop-blur-sm" />
        <Dialog.Content
          aria-describedby="open-confirm-body"
          className="fixed top-1/2 left-1/2 w-[min(440px,calc(100vw-32px))] -translate-x-1/2 -translate-y-1/2 rounded-xl border border-border bg-surface p-[22px] text-text shadow-3"
        >
          <Dialog.Title className="font-display text-xl font-semibold font-soft">
            <FormattedMessage id="open.confirm.title" values={{ risk: request?.risk ?? "" }} />
          </Dialog.Title>
          <div id="open-confirm-body" className="mt-3 grid gap-2 text-[13px]">
            <p>
              <FormattedMessage id="open.confirm.body" values={{ name: request?.name ?? "", risk: request?.risk ?? "" }} />
            </p>
            {request?.placeholder && (
              <p className="text-muted">
                <FormattedMessage id="open.confirm.placeholder" />
              </p>
            )}
          </div>
          <div className="mt-5 flex justify-end gap-2">
            {/* Cancel takes the focus: Enter on a fresh dialog must not run the file. */}
            <Dialog.Close autoFocus className={`${BUTTON} border-border bg-surface hover:bg-surface-2`}>
              <FormattedMessage id="open.confirm.cancel" />
            </Dialog.Close>
            <button type="button" onClick={onConfirm} className={`${BUTTON} border-comb bg-comb-soft text-comb hover:bg-surface-2`}>
              <FormattedMessage id="open.confirm.open" />
            </button>
          </div>
        </Dialog.Content>
      </Dialog.Portal>
    </Dialog.Root>
  );
}
