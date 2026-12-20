// SPDX-License-Identifier: GPL-3.0-or-later
// Items and candidates for the cleanup tests.
import type { CandidateView, ItemView } from "../../bindings";

export function item(id: number, name: string, size: number, more: Partial<ItemView> = {}): ItemView {
  return {
    id,
    location_id: 1,
    path: `/Users/zoe/Downloads/${name}`,
    name,
    kind: "file",
    size,
    created: null,
    modified: 0,
    last_used: null,
    category: "other",
    is_hidden: false,
    is_placeholder: false,
    is_screenshot: false,
    offline: false,
    ...more,
  };
}

export function candidate(it: ItemView, detector: string, more: Partial<CandidateView> = {}): CandidateView {
  return {
    item: it,
    detector,
    confidence: "high",
    reason: detector === "duplicate" ? "duplicate_of" : detector,
    params: {},
    reclaim_bytes: it.is_placeholder ? 0 : it.size,
    group_id: null,
    ...more,
  };
}
