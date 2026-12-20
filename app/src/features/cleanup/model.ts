// SPDX-License-Identifier: GPL-3.0-or-later
// What the Cleanup screen knows about detectors, reasons and confidence: codes from the backend
// (kipple_core::detect), turned into locale keys and ICU values here (ADR-0004).
import { Archive, Copy, Download, FileX, FolderX, HardDrive, type LucideIcon, Monitor, Package } from "lucide-react";
import type { IntlShape } from "react-intl";

import type { CandidatesSummary, CandidateView, Param, PlanView } from "../../bindings";
import { formatBytes } from "../../i18n/format";

export interface DetectorInfo {
  code: string;
  icon: LucideIcon;
  /** The detector's name. */
  label: string;
}

/** Every detector, in the order the chips show them (DESIGN.md §6 icons). */
export const DETECTORS: readonly DetectorInfo[] = [
  { code: "duplicate", icon: Copy, label: "cleanup.detector.duplicate" },
  { code: "installer_old", icon: Package, label: "cleanup.detector.installerOld" },
  { code: "large_old", icon: HardDrive, label: "cleanup.detector.largeOld" },
  { code: "screenshot_old", icon: Monitor, label: "cleanup.detector.screenshotOld" },
  { code: "download_incomplete", icon: Download, label: "cleanup.detector.downloadIncomplete" },
  { code: "archive_extracted", icon: Archive, label: "cleanup.detector.archiveExtracted" },
  { code: "empty_file", icon: FileX, label: "cleanup.detector.emptyFile" },
  { code: "empty_dir", icon: FolderX, label: "cleanup.detector.emptyDir" },
];

/** The detectors that found something, in chip order, with their count and bytes. */
export function foundDetectors(summary: CandidatesSummary): (DetectorInfo & { count: number; bytes: number })[] {
  return DETECTORS.flatMap((info) => {
    const found = summary.detectors.find((d) => d.detector === info.code);
    return found && (found.count ?? 0) > 0 ? [{ ...info, count: found.count ?? 0, bytes: found.reclaim_bytes ?? 0 }] : [];
  });
}

export function detectorInfo(code: string): DetectorInfo | undefined {
  return DETECTORS.find((d) => d.code === code);
}

const REASONS: Record<string, string> = {
  duplicate_of: "cleanup.reason.duplicateOf",
  installer_app_installed: "cleanup.reason.installerAppInstalled",
  installer_other_os: "cleanup.reason.installerOtherOs",
  archive_extracted: "cleanup.reason.archiveExtracted",
  download_incomplete: "cleanup.reason.downloadIncomplete",
  empty_file: "cleanup.reason.emptyFile",
  empty_dir: "cleanup.reason.emptyDir",
  large_old: "cleanup.reason.largeOld",
  screenshot_old: "cleanup.reason.screenshotOld",
};

/** The sentence for a reason code; one this version doesn't know gets a generic one. */
export const reasonKey = (code: string) => REASONS[code] ?? "cleanup.reason.unknown";

/** Filled eggs (of three) and the label of each confidence. */
export const CONFIDENCE: Record<string, { eggs: 1 | 2 | 3; label: string }> = {
  high: { eggs: 3, label: "cleanup.confidence.high" },
  medium: { eggs: 2, label: "cleanup.confidence.medium" },
  low: { eggs: 1, label: "cleanup.confidence.low" },
};

export const confidenceOf = (code: string) => CONFIDENCE[code] ?? CONFIDENCE.low!;

/**
 * The reason parameters as ICU values. Every value a reason sentence may use is there (0 or
 * empty when missing), so a message never shows a raw `{placeholder}`; `size` is formatted.
 */
export function reasonValues(intl: IntlShape, params: Partial<Record<string, Param>>): Record<string, string | number> {
  const number = (key: string) => (typeof params[key] === "number" ? params[key] : 0);
  return {
    age_days: number("age_days"),
    idle_days: number("idle_days"),
    copies: number("copies"),
    size: formatBytes(intl, number("size")),
    target: typeof params.target === "string" ? params.target : "other",
  };
}

/** Candidates are rows of (Item, detector): one Item can be in several. A selection holds Items. */
export type Selection = ReadonlyMap<number, CandidateView>;

/** The Items a selection would trash: not placeholders (a placeholder frees nothing here). */
export function trashable(selection: Selection): number[] {
  return [...selection.values()].filter((c) => !c.item.is_placeholder).map((c) => c.item.id);
}

export function selectionBytes(selection: Selection): number {
  let bytes = 0;
  for (const c of selection.values()) bytes += c.reclaim_bytes ?? 0;
  return bytes;
}

export interface DetectorTotal {
  detector: string;
  count: number;
  bytes: number;
}

/**
 * The dry-run dialog's per-detector summary: what the plan trashes, by the detector that
 * suggested each Item (the Items the plan left out don't count), in chip order.
 */
export function perDetector(selection: Selection, plan: PlanView): DetectorTotal[] {
  const left = new Set(plan.skipped.map((s) => s.item_id));
  const totals = new Map<string, DetectorTotal>();
  for (const c of selection.values()) {
    if (left.has(c.item.id) || c.item.is_placeholder) continue;
    const total = totals.get(c.detector) ?? { detector: c.detector, count: 0, bytes: 0 };
    total.count++;
    total.bytes += c.reclaim_bytes ?? 0;
    totals.set(c.detector, total);
  }
  const order = (code: string) => DETECTORS.findIndex((d) => d.code === code);
  return [...totals.values()].sort((a, b) => order(a.detector) - order(b.detector));
}

/** Locale key for each failure code a cleanup command can send; anything else is generic. */
const ERRORS: Record<string, string> = {
  mark_item_not_found: "cleanup.error.itemNotFound",
  mark_index_failed: "cleanup.error.indexFailed",
  mark_state_failed: "cleanup.error.stateFailed",
  index_unavailable: "cleanup.error.indexFailed",
  state_unavailable: "cleanup.error.stateFailed",
  duplicate_not_in_group: "cleanup.error.notInGroup",
  duplicate_group_not_found: "cleanup.error.groupGone",
  items_query_failed: "cleanup.error.indexFailed",
};

export const cleanupErrorKey = (code: string) => ERRORS[code] ?? "cleanup.error.unknown";
