// SPDX-License-Identifier: GPL-3.0-or-later
import { useEffect, useState } from "react";

import { commands, events, type ScanView } from "../../bindings";
import { unlistenLater } from "../../events";

/** Every Location's current or last scan, kept up to date from the scan events. */
export function useScans(): ScanView[] {
  const [scans, setScans] = useState<ScanView[]>([]);
  useEffect(() => {
    let live = true;
    // An event may arrive before the first status does: the newer one wins.
    let heard = false;
    const stop = events.scanProgress.listen((event) => {
      heard = true;
      if (live) setScans(event.payload.scans);
    });
    commands
      .scanStatus()
      .then((status) => live && !heard && setScans(status))
      .catch(() => {});
    return () => {
      live = false;
      unlistenLater(stop);
    };
  }, []);
  return scans;
}

/** Scans that haven't finished. */
export function activeScans(scans: ScanView[]): ScanView[] {
  return scans.filter((s) => s.phase === "queued" || s.phase === "running" || s.phase === "paused");
}
