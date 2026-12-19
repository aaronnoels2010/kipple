// SPDX-License-Identifier: GPL-3.0-or-later
import { FormattedMessage, useIntl } from "react-intl";

import type { LocationView, ScanView } from "../../bindings";
import { locationName } from "./format";
import { activeScans } from "./useScans";

/** The scan failure codes the backend sends (ADR-0004) → messages. */
const FAILURES: Record<string, string> = {
  scan_offline: "scan.failure.offline",
  scan_unreadable: "scan.failure.unreadable",
  scan_index_failed: "scan.failure.indexFailed",
  scan_not_started: "scan.failure.notStarted",
  job_panicked: "scan.failure.jobPanicked",
  job_not_started: "scan.failure.jobNotStarted",
};

/** Scan progress: what's being scanned and how many Items were seen, and any scan that failed.
 * The total isn't known ahead of a scan, so there is no percentage. */
export function ScanStatus({ scans, locations }: { scans: ScanView[]; locations: LocationView[] }) {
  const intl = useIntl();
  const active = activeScans(scans);
  const failed = scans.filter((s) => s.phase === "failed");
  if (active.length === 0 && failed.length === 0) return null;
  const nameOf = (id: number) => {
    const location = locations.find((l) => l.id === id);
    return location ? locationName(location) : "";
  };
  return (
    <div className="grid gap-1" aria-live="polite">
      {active.map((scan) => (
        <p key={scan.location_id} className="flex items-center gap-2 rounded-md bg-surface-2 px-3 py-1.5 text-muted">
          <span aria-hidden="true" className={`size-2 rounded-full bg-yolk ${scan.phase === "running" ? "animate-pulse" : ""}`} />
          <FormattedMessage
            id={scan.phase === "paused" ? "scan.paused" : scan.phase === "queued" ? "scan.queued" : "scan.running"}
            values={{ name: nameOf(scan.location_id), count: intl.formatNumber(scan.items ?? 0) }}
          />
        </p>
      ))}
      {failed.map((scan) => (
        <p key={scan.location_id} role="alert" className="rounded-md bg-comb-soft px-3 py-1.5 text-comb">
          <FormattedMessage
            id={FAILURES[scan.failure ?? ""] ?? "scan.failure.unknown"}
            values={{ name: nameOf(scan.location_id) }}
          />
        </p>
      ))}
    </div>
  );
}
