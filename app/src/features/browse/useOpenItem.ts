// SPDX-License-Identifier: GPL-3.0-or-later
import { useCallback, useState } from "react";

import { commands, type OpenConfirmation } from "../../bindings";

/** Locale key for each failure code the backend can send; anything else gets the generic one. */
const ERRORS: Record<string, string> = {
  item_not_found: "open.error.itemNotFound",
  item_offline: "open.error.itemOffline",
  item_outside_location: "open.error.itemOutsideLocation",
  item_missing: "open.error.itemMissing",
  item_protected: "open.error.itemProtected",
  item_link: "open.error.itemLink",
  item_excluded: "open.error.itemExcluded",
  open_failed: "open.error.openFailed",
};
export const errorKey = (code: string) => ERRORS[code] ?? "open.error.unknown";

export interface PendingOpen extends OpenConfirmation {
  id: number;
}

/**
 * Open and reveal (K-2.10). The UI sends only the Item ID. For a program, installer or script the
 * backend answers the first `items_open` with a confirmation request; the dialog shows it, and
 * confirming sends the request's token back. The UI never decides what needs asking.
 */
export function useOpenItem() {
  const [pending, setPending] = useState<PendingOpen>();
  const [error, setError] = useState<string>();

  const run = useCallback(async (id: number, token: string | null) => {
    setError(undefined);
    try {
      const result = await commands.itemsOpen(id, token);
      if (result.status === "error") return setError(errorKey(result.error.code));
      if (result.data.confirm) setPending({ ...result.data.confirm, id });
    } catch {
      setError(errorKey(""));
    }
  }, []);

  const open = useCallback((id: number) => run(id, null), [run]);
  const confirm = useCallback(() => {
    const request = pending;
    setPending(undefined);
    if (request) void run(request.id, request.token);
  }, [pending, run]);
  const cancel = useCallback(() => setPending(undefined), []);

  const reveal = useCallback(async (id: number) => {
    setError(undefined);
    try {
      const result = await commands.itemsReveal(id);
      if (result.status === "error") setError(errorKey(result.error.code));
    } catch {
      setError(errorKey(""));
    }
  }, []);

  return { open, reveal, pending, confirm, cancel, error, dismissError: () => setError(undefined) };
}
