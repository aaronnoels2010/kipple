// SPDX-License-Identifier: GPL-3.0-or-later
import { useInfiniteQuery, useQuery, useQueryClient } from "@tanstack/react-query";
import { useCallback, useEffect, useState } from "react";

import {
  type CandidatesCursor,
  type CandidatesPage,
  type CandidatesSummary,
  commands,
  type DetectorsFinished,
  type DetectorsProgress,
  type DuplicateGroupsPage,
  events,
} from "../../bindings";
import { unlistenLater } from "../../events";
import { BackendError } from "../browse/useItems";

/** Candidates per request: a screen holds ~15 rows. */
export const CANDIDATE_PAGE = 100;
/** Duplicate groups per request (each comes with its copies). */
export const GROUP_PAGE = 30;

const summaryKey = ["candidates", "summary"] as const;
const listKey = (detector: string | null) => ["candidates", "list", detector] as const;
export const groupsKey = ["duplicates", "groups"] as const;

/** Count and bytes per detector (offline Locations left out). */
export function useCandidateSummary() {
  return useQuery({
    queryKey: summaryKey,
    queryFn: async (): Promise<CandidatesSummary> => {
      const result = await commands.candidatesSummary();
      if (result.status === "error") throw new BackendError(result.error.code);
      return result.data;
    },
  });
}

/** The candidates of one detector, or all, biggest first, a page at a time. */
export function useCandidates(detector: string | null, enabled = true) {
  return useInfiniteQuery({
    queryKey: listKey(detector),
    enabled,
    initialPageParam: null as CandidatesCursor | null,
    queryFn: async ({ pageParam }): Promise<CandidatesPage> => {
      const result = await commands.candidatesQuery(detector, pageParam, CANDIDATE_PAGE);
      if (result.status === "error") throw new BackendError(result.error.code);
      return result.data;
    },
    getNextPageParam: (last) => last.next,
  });
}

/** The groups of duplicates with their copies, a page at a time. */
export function useDuplicateGroups() {
  return useInfiniteQuery({
    queryKey: groupsKey,
    initialPageParam: null as number | null,
    queryFn: async ({ pageParam }): Promise<DuplicateGroupsPage> => {
      const result = await commands.duplicatesGroups(pageParam, GROUP_PAGE);
      if (result.status === "error") throw new BackendError(result.error.code);
      return result.data;
    },
    getNextPageParam: (last) => last.next,
  });
}

/** Refetches every candidate list, the summary and the duplicate groups. */
export function useRefreshCandidates() {
  const client = useQueryClient();
  return useCallback(() => {
    void client.invalidateQueries({ queryKey: ["candidates"] });
    void client.invalidateQueries({ queryKey: ["duplicates"] });
  }, [client]);
}

/**
 * Where the hash pass and the detectors are (`detectors_status`, then `DetectorsProgress`), and
 * how the last run ended. A run that is done refetches what the detectors found.
 */
export function useAnalysis() {
  const client = useQueryClient();
  const [progress, setProgress] = useState<DetectorsProgress | null>(null);
  const [finished, setFinished] = useState<DetectorsFinished | null>(null);
  useEffect(() => {
    let mounted = true;
    commands
      .detectorsStatus()
      .then((p) => mounted && p && setProgress((now) => now ?? p))
      .catch(() => {}); // outside Tauri
    const stopProgress = events.detectorsProgress.listen((e) => setProgress(e.payload));
    const stopFinished = events.detectorsFinished.listen((e) => {
      setFinished(e.payload);
      if (e.payload.outcome === "done") {
        void client.invalidateQueries({ queryKey: ["candidates"] });
        void client.invalidateQueries({ queryKey: ["duplicates"] });
      }
    });
    return () => {
      mounted = false;
      unlistenLater(stopProgress);
      unlistenLater(stopFinished);
    };
  }, [client]);
  return { progress, finished };
}
