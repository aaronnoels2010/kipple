// SPDX-License-Identifier: GPL-3.0-or-later
import type { ReactNode } from "react";
import { FormattedMessage } from "react-intl";

/**
 * Confidence as eggs (DESIGN.md §3: ●●● high, ●●○ medium, ●○○ low), never as colour alone: the
 * label is shown, or is the accessible name when `showLabel` is off.
 */
export function ConfidenceEggs({
  eggs,
  label,
  showLabel = false,
  after,
}: {
  eggs: 1 | 2 | 3;
  label: string;
  showLabel?: boolean;
  /** Right after the label, inside it (a list row's hidden comma). */
  after?: ReactNode;
}) {
  return (
    <span className="inline-flex items-center gap-[3px]">
      {[1, 2, 3].map((n) => (
        <span
          key={n}
          aria-hidden="true"
          className={`h-[9px] w-[7px] rounded-egg border ${n <= eggs ? "border-yolk-ink bg-yolk" : "border-border-strong bg-surface-3"}`}
        />
      ))}
      <span className={showLabel ? "ms-1 text-[11.5px] font-semibold text-muted" : "sr-only"}>
        <FormattedMessage id={label} />
        {after}
      </span>
    </span>
  );
}
