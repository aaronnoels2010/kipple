// SPDX-License-Identifier: GPL-3.0-or-later
import type { StepView } from "../../bindings";

/** The steps the builder offers, in menu order. (`set` is for the inline rename only.) */
export const STEP_TYPES = [
  "replace",
  "remove",
  "prefix",
  "suffix",
  "sequence",
  "case",
  "date",
  "trim",
  "normalise",
  "extension",
] as const;
export type BuilderType = (typeof STEP_TYPES)[number];

/** A step of the pipeline with an ID of its own, so reordering keeps each card's state. */
export interface Draft {
  key: number;
  step: StepView;
}

let nextKey = 1;
export const withKey = (step: StepView): Draft => ({ key: nextKey++, step });

/** A new step with sensible starting values. */
export function newStep(type: BuilderType): StepView {
  switch (type) {
    case "replace":
      return { type, find: "", with: "", regex: false, match_case: false, scope: "stem" };
    case "remove":
      return { type, chars: "", scope: "stem" };
    case "prefix":
    case "suffix":
      return { type, text: "" };
    case "sequence":
      return { type, start: 1, by: 1, digits: 3, position: "end", separator: "_" };
    case "case":
      return { type, style: "lower", scope: "stem" };
    case "date":
      return { type, source: "modified", format: "%Y-%m-%d", position: "start", separator: "_" };
    case "trim":
      return { type };
    case "normalise":
      return { type, mode: "strip_accents" };
    case "extension":
      return { type, to: "" };
  }
}

/** `list` with the item at `from` moved to index `to`. */
export function move<T>(list: readonly T[], from: number, to: number): T[] {
  if (from === to || from < 0 || from >= list.length || to < 0 || to >= list.length) return [...list];
  const copy = [...list];
  const [item] = copy.splice(from, 1);
  copy.splice(to, 0, item!);
  return copy;
}

export interface Diff {
  prefix: string;
  /** What the old name had between the shared start and the shared end. */
  before: string;
  /** What the new name has there. */
  after: string;
  suffix: string;
}

/** The shared start and end of two names, so only the changed part can be highlighted. Works on
 * whole characters (never splits a surrogate pair). */
export function diffParts(oldName: string, newName: string): Diff {
  const a = Array.from(oldName);
  const b = Array.from(newName);
  let start = 0;
  while (start < a.length && start < b.length && a[start] === b[start]) start++;
  let end = 0;
  while (end < a.length - start && end < b.length - start && a[a.length - 1 - end] === b[b.length - 1 - end]) end++;
  return {
    prefix: a.slice(0, start).join(""),
    before: a.slice(start, a.length - end).join(""),
    after: b.slice(start, b.length - end).join(""),
    suffix: a.slice(a.length - end).join(""),
  };
}

/** Minutes east of UTC: what date steps need to write local dates. */
export const utcOffsetMinutes = () => -new Date().getTimezoneOffset();
