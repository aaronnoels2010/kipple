// SPDX-License-Identifier: GPL-3.0-or-later
import type { ReactNode } from "react";

/** The locale key for a backend error code (ADR-0004), or `fallback` for a code not in `keys`. */
export function errorKey(keys: Record<string, string>, code: string, fallback: string): string {
  return keys[code] ?? fallback;
}

/** An inline message: an error is announced at once, a status politely. */
export function Notice({ kind, children }: { kind: "error" | "status"; children: ReactNode }) {
  return kind === "error" ? (
    <p role="alert" className="mt-3 rounded-md bg-comb-soft px-3 py-2 text-comb">
      {children}
    </p>
  ) : (
    <p role="status" className="mt-3 text-muted">
      {children}
    </p>
  );
}
