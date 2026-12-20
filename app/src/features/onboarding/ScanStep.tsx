// SPDX-License-Identifier: GPL-3.0-or-later
// Onboarding step 3: the first scan, live. The scans started when the folders were added;
// this only shows them. There is no percentage: a scan doesn't know its total ahead.
import { FormattedMessage, useIntl } from "react-intl";

import { Hen } from "../../components/Hen";
import { ScanStatus } from "../browse/ScanStatus";
import { useLocations } from "../browse/useLocations";
import { activeScans, useScans } from "../browse/useScans";
import { PRIMARY, type StepProps, StepFrame } from "./StepFrame";

/** The scans of the folders Kipple manages, and whether all of them have ended. */
export function useFirstScan() {
  const scans = useScans();
  const { data: locations = [] } = useLocations();
  const managed = locations.filter((l) => l.enabled);
  const mine = scans.filter((s) => managed.some((l) => l.id === s.location_id));
  // A folder without a scan yet hasn't been scanned: not done.
  const finished = mine.length >= managed.length && activeScans(mine).length === 0;
  const items = mine.reduce((sum, s) => sum + (s.items ?? 0), 0);
  return { scans: mine, locations, folders: managed.length, finished, items };
}

export function ScanStep({ next }: StepProps) {
  const intl = useIntl();
  const { scans, locations, finished, items } = useFirstScan();
  return (
    <StepFrame
      step="scan"
      title={<FormattedMessage id={finished ? "onboarding.scan.doneTitle" : "onboarding.scan.title"} />}
      actions={
        <button type="button" className={PRIMARY} disabled={!finished} onClick={next}>
          <FormattedMessage id="onboarding.continue" />
        </button>
      }
    >
      <div className="flex items-center gap-4">
        {!finished && <Hen state="nesting" className="size-16 shrink-0" />}
        <p className="text-muted">
          <FormattedMessage
            id={finished ? "onboarding.scan.doneBody" : "onboarding.scan.body"}
            values={{ count: items }}
          />
        </p>
      </div>
      {!finished && (
        <div
          role="progressbar"
          aria-label={intl.formatMessage({ id: "onboarding.scan.progress" })}
          className="h-2 overflow-hidden rounded-full bg-surface-3"
        >
          <div className="h-full w-full animate-pulse bg-yolk" />
        </div>
      )}
      <ScanStatus scans={scans} locations={locations} />
    </StepFrame>
  );
}
