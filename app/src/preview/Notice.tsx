// SPDX-License-Identifier: GPL-3.0-or-later
import type { ReactNode } from "react";
import { FormattedMessage } from "react-intl";

/** A calm message in place of a preview, with the "open in default app" way out. */
export function Notice({ children, onOpenDefault }: { children: ReactNode; onOpenDefault?: () => void }) {
  return (
    <div role="status" className="grid h-full content-center justify-items-center gap-3 p-6 text-center text-muted">
      <p className="max-w-[40ch]">{children}</p>
      {onOpenDefault && (
        <button
          type="button"
          onClick={onOpenDefault}
          className="rounded-md border border-border-strong bg-surface px-3 py-1.5 text-text hover:bg-surface-2 focus-visible:outline-2 focus-visible:outline-focus"
        >
          <FormattedMessage id="preview.openDefault" />
        </button>
      )}
    </div>
  );
}
