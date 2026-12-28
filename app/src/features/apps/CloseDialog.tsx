// SPDX-License-Identifier: GPL-3.0-or-later
import * as Dialog from "@radix-ui/react-dialog";
import { useState } from "react";
import { FormattedMessage } from "react-intl";

import { type AppUseView, commands } from "../../bindings";
import { BUTTON_SM } from "../../components/Banner";
import { Modal } from "../../components/Modal";

const TEXT = { ask: "apps.close.ask", closing: "apps.close.closing", open: "apps.close.open", refused: "apps.close.refused" } as const;

/** Closes a running app (ADR-0009): it is asked first, and only stopped by force when it stays
 * open and the user says so again. */
export function CloseDialog({ app, onDone }: { app: AppUseView; onDone: (closed: boolean) => void }) {
  const [state, setState] = useState<keyof typeof TEXT>("ask");
  const force = state === "open";
  const close = async () => {
    setState("closing");
    const result = await commands.appsClose(app.name, force).catch(() => null);
    if (result?.status !== "ok") setState("refused");
    else if (result.data) onDone(true);
    else setState("open");
  };
  return (
    <Modal open onOpenChange={(open) => !open && state !== "closing" && onDone(false)} width={440}>
      <Dialog.Title className="font-display text-[19px] font-semibold">
        <FormattedMessage id={force ? "apps.close.force.title" : "apps.close.title"} values={{ app: app.name }} />
      </Dialog.Title>
      <Dialog.Description className="mt-2 text-muted" role={state === "ask" ? undefined : "status"}>
        <FormattedMessage id={TEXT[state]} values={{ app: app.name, count: app.processes }} />
      </Dialog.Description>
      <div className="mt-5 flex justify-end gap-2">
        <button type="button" disabled={state === "closing"} onClick={() => onDone(false)} className={BUTTON_SM}>
          <FormattedMessage id="apps.close.cancel" />
        </button>
        {state !== "refused" && (
          <button type="button" disabled={state === "closing"} onClick={() => void close()} className={`${BUTTON_SM} ${force ? "text-comb" : ""}`}>
            <FormattedMessage id={force ? "apps.close.force.go" : "apps.close.go"} />
          </button>
        )}
      </div>
    </Modal>
  );
}
