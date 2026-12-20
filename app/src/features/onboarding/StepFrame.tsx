// SPDX-License-Identifier: GPL-3.0-or-later
// The page every onboarding step shares, and the step order.
import { type ReactNode, useEffect, useRef } from "react";
import { FormattedMessage } from "react-intl";

import type { OnboardingStep } from "../../bindings";
import { useSetOnboardingStep } from "./useOnboarding";

const BUTTON = "inline-flex h-[42px] items-center gap-2 rounded-md border px-4 font-semibold shadow-1 disabled:opacity-50";
export const PRIMARY = `${BUTTON} border-transparent bg-yolk text-on-yolk hover:bg-yolk-hover`;
export const SECONDARY = `${BUTTON} border-border bg-surface hover:bg-surface-2`;
export const GHOST = "inline-flex h-[34px] items-center rounded-md px-3 font-semibold text-muted hover:bg-surface-2 hover:text-text";

/** The numbered steps, in order (the welcome comes before them). */
const NUMBERED: readonly OnboardingStep[] = ["locations", "permissions", "scan", "quick_wins"];
export const ORDER: readonly OnboardingStep[] = ["welcome", ...NUMBERED];

export interface StepProps {
  /** Saves the next step and shows it. */
  next: () => void;
}

/** One step's page: the step number, a display title (focused when the step appears, so screen
 * readers announce it), the content and the step's buttons, with Back where there is one. */
export function StepFrame({
  step,
  title,
  children,
  actions,
}: {
  step: OnboardingStep;
  title: ReactNode;
  children: ReactNode;
  actions: ReactNode;
}) {
  const go = useSetOnboardingStep();
  const titleRef = useRef<HTMLHeadingElement>(null);
  useEffect(() => titleRef.current?.focus(), [step]);
  const number = NUMBERED.indexOf(step) + 1;
  const previous = ORDER[ORDER.indexOf(step) - 1];
  return (
    <section aria-labelledby="onboarding-title" className="grid gap-5">
      {number > 0 && (
        <div className="flex items-center gap-3 text-[12.5px] text-muted">
          <FormattedMessage id="onboarding.stepOf" values={{ step: number, total: NUMBERED.length }} />
          <span aria-hidden="true" className="flex gap-1.5">
            {NUMBERED.map((s, i) => (
              <span key={s} className={`h-1.5 w-6 rounded-full ${i < number ? "bg-yolk" : "bg-surface-3"}`} />
            ))}
          </span>
        </div>
      )}
      {/* Not interactive, so no focus ring: it's only focused to be announced. */}
      <h1
        id="onboarding-title"
        ref={titleRef}
        tabIndex={-1}
        className="font-display text-[34px] leading-tight font-semibold tracking-[-0.02em] font-soft outline-none"
      >
        {title}
      </h1>
      {children}
      <div className="flex flex-wrap items-center gap-3 pt-2">
        {actions}
        {previous && number > 0 && (
          <button type="button" className={GHOST} onClick={() => go(previous)}>
            <FormattedMessage id="onboarding.back" />
          </button>
        )}
      </div>
    </section>
  );
}
