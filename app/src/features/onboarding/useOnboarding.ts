// SPDX-License-Identifier: GPL-3.0-or-later
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useCallback } from "react";

import { commands, type OnboardingStep } from "../../bindings";
import { settingsPatch } from "../../screens/settingsPatch";

const ONBOARDING_KEY = ["onboarding"] as const;

/** The saved onboarding step: `undefined` while loading, `null` when there are no settings
 * (outside Tauri, or the backend failed), and then the app shows as usual. */
export function useOnboardingStep(): OnboardingStep | null | undefined {
  return useQuery({
    queryKey: ONBOARDING_KEY,
    queryFn: async (): Promise<OnboardingStep | null> => {
      const result = await commands.settingsGet().catch(() => null);
      // `?.`: a backend without settings answers nothing at all.
      return result?.status === "ok" ? (result.data?.onboarding ?? null) : null;
    },
  }).data;
}

/** Moves onboarding to `step` at once and saves it, so a restart resumes there. A failed save
 * only costs the resume: the step still changes. */
export function useSetOnboardingStep(): (step: OnboardingStep) => void {
  const client = useQueryClient();
  return useCallback(
    (step: OnboardingStep) => {
      client.setQueryData(ONBOARDING_KEY, step);
      void commands.settingsSet(settingsPatch({ onboarding: step })).catch(() => {});
    },
    [client],
  );
}
