// SPDX-License-Identifier: GPL-3.0-or-later
// Onboarding step 4: what the first scan turned up, and the way into Cleanup. Nothing is
// changed here: the suggestions are reviewed in Cleanup first (ADR-0002).
import { Sparkles } from "lucide-react";
import { FormattedMessage, useIntl } from "react-intl";

import { Hen } from "../../components/Hen";
import { formatBytes, formatFiles } from "../../i18n/format";
import type { SectionId } from "../../shell/sections";
import { useFirstScan } from "./ScanStep";
import { PRIMARY, SECONDARY, StepFrame } from "./StepFrame";
import { useQuickWins } from "./useQuickWins";

/** `detector`: Cleanup opens on that detector's chip. */
export function QuickWinsStep({ onFinish }: { onFinish: (section: SectionId, detector?: string) => void }) {
  const intl = useIntl();
  const { items, folders } = useFirstScan();
  const wins = useQuickWins();
  return (
    <div className="grid justify-items-start gap-5">
      <Hen state="happy" className="size-24" />
      <StepFrame
        step="quick_wins"
        title={<FormattedMessage id="onboarding.quickWins.title" />}
        actions={
          <>
            <button type="button" className={PRIMARY} onClick={() => onFinish("cleanup")}>
              <Sparkles size={16} strokeWidth={1.9} aria-hidden="true" />
              <FormattedMessage id="onboarding.quickWins.review" />
            </button>
            <button type="button" className={SECONDARY} onClick={() => onFinish("overview")}>
              <FormattedMessage id="onboarding.quickWins.overview" />
            </button>
          </>
        }
      >
        <p className="text-muted">
          <FormattedMessage
            id="onboarding.quickWins.summary"
            values={{ items, folders }}
          />
        </p>
        {wins && wins.length > 0 ? (
          <ul className="grid w-full gap-1 rounded-lg border border-border bg-surface p-2 shadow-1">
            {wins.map((win) => (
              <li key={win.detector}>
                <button
                  type="button"
                  onClick={() => onFinish("cleanup", win.detector)}
                  className="flex min-h-9 w-full items-center justify-between gap-3 rounded-md px-2 text-left hover:bg-surface-2"
                >
                  <span className="font-medium">
                    <FormattedMessage id={win.label} />
                  </span>
                  <span className="font-mono text-xs text-muted tabular-nums">
                    {formatFiles(intl, win.count)} · {formatBytes(intl, win.bytes)}
                  </span>
                </button>
              </li>
            ))}
          </ul>
        ) : (
          <p className="text-muted">
            <FormattedMessage id="onboarding.quickWins.pending" />
          </p>
        )}
      </StepFrame>
    </div>
  );
}
