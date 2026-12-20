// SPDX-License-Identifier: GPL-3.0-or-later
import * as ToggleGroup from "@radix-ui/react-toggle-group";
import { Monitor, Moon, Sun } from "lucide-react";
import { useEffect, useId, useRef, useState } from "react";
import { FormattedMessage } from "react-intl";

import { commands, type ThemePreference } from "../bindings";
import { Card } from "../components/Card";
import { useSetOnboardingStep } from "../features/onboarding/useOnboarding";
import { useAppearance } from "../theme/useAppearance";
import { DataCard } from "./DataCard";
import { LocationsCard } from "./LocationsCard";
import { PreferencesCard } from "./PreferencesCard";

const THEMES = [
  { value: "light", icon: Sun, label: "settings.theme.light" },
  { value: "dark", icon: Moon, label: "settings.theme.dark" },
  { value: "system", icon: Monitor, label: "settings.theme.system" },
] as const satisfies readonly { value: ThemePreference; icon: unknown; label: string }[];

function ThemeSwitch() {
  const labelId = useId();
  const { appearance, setPreference } = useAppearance();
  // Radix's single toggle group is a radiogroup whose arrows only move the focus; a radio's arrows
  // choose too (WAI-ARIA APG, K-8.5). Captured before the item moves the focus.
  const arrowed = useRef(false);
  return (
    <div className="flex flex-wrap items-center justify-between gap-3">
      <span id={labelId}>
        <FormattedMessage id="settings.theme" />
      </span>
      <ToggleGroup.Root
        type="single"
        aria-labelledby={labelId}
        value={appearance?.preference ?? ""}
        // Radix reports "" when the active item is clicked again: keep the current choice.
        onValueChange={(value) => value && void setPreference(value as ThemePreference)}
        onKeyDownCapture={(e) => {
          arrowed.current = /^(Arrow(Left|Right|Up|Down)|Home|End)$/.test(e.key);
        }}
        className="inline-flex gap-0.5 rounded-full border border-border bg-surface-2 p-[3px]"
      >
        {THEMES.map(({ value, icon: Icon, label }) => (
          <ToggleGroup.Item
            key={value}
            value={value}
            onFocus={() => {
              if (!arrowed.current) return;
              arrowed.current = false;
              void setPreference(value);
            }}
            className="inline-flex h-7 items-center gap-1.5 rounded-full px-3 text-[12.5px] font-semibold text-muted hover:text-text data-[state=on]:bg-surface data-[state=on]:text-text data-[state=on]:shadow-1"
          >
            <Icon size={14} strokeWidth={1.9} />
            <FormattedMessage id={label} />
          </ToggleGroup.Item>
        ))}
      </ToggleGroup.Root>
    </div>
  );
}

function useVersion() {
  const [version, setVersion] = useState<string>();
  useEffect(() => {
    let mounted = true;
    commands
      .appInfo()
      .then((info) => mounted && setVersion(info.version))
      // Outside Tauri (plain `vite dev` in a browser) there is no backend: show no version.
      .catch(() => {});
    return () => {
      mounted = false;
    };
  }, []);
  return version;
}

export function SettingsScreen() {
  const version = useVersion();
  const setOnboarding = useSetOnboardingStep();
  return (
    <div className="grid max-w-[640px] gap-4">
      <LocationsCard />
      <Card title={<FormattedMessage id="settings.appearance" />}>
        <ThemeSwitch />
      </Card>
      <PreferencesCard />
      <DataCard />
      <Card title={<FormattedMessage id="settings.about" />}>
        {version && (
          <p className="font-mono text-xs text-muted">
            <FormattedMessage id="settings.version" values={{ version }} />
          </p>
        )}
        <button
          type="button"
          onClick={() => setOnboarding("welcome")}
          className="mt-3 inline-flex h-[34px] items-center rounded-md border border-border bg-surface px-3.5 font-semibold shadow-1 hover:bg-surface-2"
        >
          <FormattedMessage id="settings.runSetup" />
        </button>
      </Card>
    </div>
  );
}
