// SPDX-License-Identifier: GPL-3.0-or-later
// Onboarding (K-8.1, DESIGN.md §10): welcome → pick locations → permissions guide → first scan
// → quick wins. Every step is saved as it is reached, so quitting resumes there; "Skip setup"
// ends it from any step. It replaces the app shell until it is done.
import { FormattedMessage } from "react-intl";

import type { OnboardingStep } from "../../bindings";
import { Hen } from "../../components/Hen";
import { Wordmark } from "../../components/Wordmark";
import type { SectionId } from "../../shell/sections";
import { LocationsStep } from "./LocationsStep";
import { PermissionsStep } from "./PermissionsStep";
import { QuickWinsStep } from "./QuickWinsStep";
import { ScanStep } from "./ScanStep";
import { GHOST, ORDER, PRIMARY, type StepProps, StepFrame } from "./StepFrame";
import { useSetOnboardingStep } from "./useOnboarding";

function WelcomeStep({ next }: StepProps) {
  return (
    <div className="grid justify-items-start gap-5">
      <Hen state="idle" className="size-28" />
      <StepFrame
        step="welcome"
        title={<FormattedMessage id="onboarding.welcome.title" />}
        actions={
          <button type="button" className={PRIMARY} onClick={next}>
            <FormattedMessage id="onboarding.welcome.start" />
          </button>
        }
      >
        <p className="max-w-[52ch] text-[15px] text-muted">
          <FormattedMessage id="onboarding.welcome.body" />
        </p>
        <p className="max-w-[52ch] text-muted">
          <FormattedMessage id="onboarding.welcome.privacy" />
        </p>
      </StepFrame>
    </div>
  );
}

/** The whole onboarding. `onFinish` opens the app on a section once it is done or skipped. */
export function Onboarding({
  step,
  onFinish,
}: {
  step: OnboardingStep;
  /** `detector`: Cleanup opens on that detector's chip. */
  onFinish: (section: SectionId, detector?: string) => void;
}) {
  const go = useSetOnboardingStep();
  const finish = (section: SectionId, detector?: string) => {
    go("done");
    onFinish(section, detector);
  };
  const next = () => go(ORDER[ORDER.indexOf(step) + 1] ?? "done");
  return (
    <div className="grid h-screen grid-rows-[auto_1fr] bg-bg text-text">
      <header className="flex items-center justify-between px-6 py-4">
        <Wordmark className="text-[26px]" />
        <button type="button" className={GHOST} onClick={() => finish("overview")}>
          <FormattedMessage id="onboarding.skip" />
        </button>
      </header>
      <main className="min-h-0 overflow-auto px-6 pb-10">
        <div className="mx-auto max-w-[640px] pt-[6vh]">
          {step === "welcome" ? (
            <WelcomeStep next={next} />
          ) : step === "locations" ? (
            <LocationsStep next={next} />
          ) : step === "permissions" ? (
            <PermissionsStep next={next} />
          ) : step === "scan" ? (
            <ScanStep next={next} />
          ) : (
            <QuickWinsStep onFinish={finish} />
          )}
        </div>
      </main>
    </div>
  );
}
