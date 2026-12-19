// SPDX-License-Identifier: GPL-3.0-or-later
import { useEffect, useState } from "react";

import { type Coded, commands, type PreviewOpened } from "../bindings";

export type PreviewState =
  | { status: "loading" }
  | { status: "ready"; opened: PreviewOpened }
  | { status: "error"; error: Coded };

const UNKNOWN: Coded = { code: "unknown", params: {} };

/** `preview.open` for an Item: a token URL from the backend, or a code saying why not. The
 * webview only ever sends the Item's ID (ADR-0007). */
export function usePreview(itemId: number): PreviewState {
  const [state, setState] = useState<PreviewState>({ status: "loading" });
  useEffect(() => {
    let current = true;
    setState({ status: "loading" });
    commands
      .previewOpen(itemId)
      .catch(() => ({ status: "error" as const, error: UNKNOWN }))
      .then((result) => {
        if (!current) return;
        setState(
          result.status === "ok" ? { status: "ready", opened: result.data } : { status: "error", error: result.error },
        );
      });
    return () => {
      current = false;
    };
  }, [itemId]);
  return state;
}
