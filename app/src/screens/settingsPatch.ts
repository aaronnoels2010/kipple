// SPDX-License-Identifier: GPL-3.0-or-later
import type { SettingsPatch } from "../bindings";

/** A full `settings_set` patch from the fields to change: the rest stay as they are (`null`). */
export function settingsPatch(change: Partial<SettingsPatch>): SettingsPatch {
  return {
    language: null,
    launch_at_login: null,
    keep_in_tray: null,
    keep_clean: null,
    clean_limit_gb: null,
    update_check: null,
    thresholds: null,
    onboarding: null,
    keep_rule: null,
    ...change,
  };
}
