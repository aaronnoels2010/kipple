// SPDX-License-Identifier: GPL-3.0-or-later
// Settings → Preferences (K-8.2): language, launch at login, update check, detector thresholds.
// The backend owns the values and the rules (ranges, portable mode); this only shows and sends.
import { useCallback, useEffect, useId, useState } from "react";
import { FormattedMessage, useIntl } from "react-intl";

import { type Coded, commands, type LanguagePreference, type SettingsPatch, type SettingsView, type Thresholds } from "../bindings";
import { Card } from "../components/Card";
import { errorKey, Notice } from "../components/Notice";
import { Switch } from "../components/Switch";
import { LANGUAGE_CHANGED } from "../i18n/I18nProvider";
import { currentOs } from "../shell/platform";
import { settingsPatch } from "./settingsPatch";

export const SETTINGS_ERRORS: Record<string, string> = {
  settings_not_in_portable_mode: "settings.error.portable",
  settings_autostart_failed: "settings.error.autostart",
  settings_tray_failed: "settings.error.tray",
  settings_save_failed: "settings.error.save",
};

const LANGUAGES = [
  { value: "system", label: "settings.language.system" },
  { value: "en", label: "settings.language.en" },
  { value: "nl", label: "settings.language.nl" },
] as const satisfies readonly { value: LanguagePreference; label: string }[];

const THRESHOLDS = [
  { key: "installer_age_days", label: "settings.threshold.installerDays" },
  { key: "screenshot_age_days", label: "settings.threshold.screenshotDays" },
  { key: "large_file_mb", label: "settings.threshold.largeMb" },
  { key: "large_old_months", label: "settings.threshold.largeOldMonths" },
] as const satisfies readonly { key: keyof Thresholds; label: string }[];

export function useSettings() {
  const [settings, setSettings] = useState<SettingsView>();
  const [error, setError] = useState<Coded>();
  useEffect(() => {
    let mounted = true;
    commands
      .settingsGet()
      .then((r) => mounted && (r.status === "ok" ? setSettings(r.data) : setError(r.error)))
      .catch(() => {}); // outside Tauri: no settings
    return () => {
      mounted = false;
    };
  }, []);
  const change = useCallback(async (patch: Partial<SettingsPatch>) => {
    setError(undefined);
    const r = await commands.settingsSet(settingsPatch(patch)).catch((): { status: "error"; error: Coded } => ({
      status: "error",
      error: { code: "unknown", params: {} },
    }));
    if (r.status === "ok") {
      setSettings(r.data);
      if (patch.language) window.dispatchEvent(new Event(LANGUAGE_CHANGED));
    } else setError(r.error);
  }, []);
  return { settings, error, change };
}

function Row({ label, children }: { label: string; children: React.ReactNode }) {
  return (
    <div className="flex min-h-9 flex-wrap items-center justify-between gap-3">
      <span>{label}</span>
      {children}
    </div>
  );
}

const FIELD = "h-[30px] rounded-md border border-border bg-surface px-2 text-text";

function ThresholdField({ label, value, onCommit }: { label: string; value: number; onCommit: (n: number) => void }) {
  const id = useId();
  const [text, setText] = useState(String(value));
  // Follow a new value from the backend during render, not in an effect: a pending effect would run
  // before the next keystroke is applied and overwrite what the user just typed.
  const [shown, setShown] = useState(value);
  if (shown !== value) {
    setShown(value);
    setText(String(value));
  }
  const commit = () => {
    const n = Number.parseInt(text, 10);
    if (Number.isFinite(n) && n !== value) onCommit(n);
    else setText(String(value));
  };
  return (
    <div className="flex min-h-9 flex-wrap items-center justify-between gap-3">
      <label htmlFor={id}>{label}</label>
      <input
        id={id}
        type="number"
        min={1}
        max={100000}
        inputMode="numeric"
        value={text}
        onChange={(e) => setText(e.target.value)}
        onBlur={commit}
        onKeyDown={(e) => e.key === "Enter" && commit()}
        className={`${FIELD} w-24 text-right font-mono`}
      />
    </div>
  );
}

/** From how many GB to clean up Kipple says so. */
const CLEAN_LIMITS = [5, 10, 20, 50, 100];

export function PreferencesCard() {
  const intl = useIntl();
  const languageId = useId();
  const { settings, error, change } = useSettings();
  if (!settings) return null;
  const login = intl.formatMessage({ id: "settings.launchAtLogin" });
  const tray = intl.formatMessage({ id: "settings.keepInTray" }, { bar: intl.formatMessage({ id: "settings.trayBar" }, { os: currentOs() }) });
  const clean = intl.formatMessage({ id: "watch.setting" });
  const limit = intl.formatMessage({ id: "watch.limit" });
  const updates = intl.formatMessage({ id: "settings.updateCheck" });
  return (
    <Card title={<FormattedMessage id="settings.preferences" />}>
      <div className="grid gap-1">
        <div className="flex min-h-9 flex-wrap items-center justify-between gap-3">
          <label htmlFor={languageId}>
            <FormattedMessage id="settings.language" />
          </label>
          <select
            id={languageId}
            value={settings.language}
            onChange={(e) => change({ language: e.target.value as LanguagePreference })}
            className={FIELD}
          >
            {LANGUAGES.map(({ value, label }) => (
              <option key={value} value={value}>
                {intl.formatMessage({ id: label })}
              </option>
            ))}
          </select>
        </div>
        <Row label={login}>
          <Switch
            label={login}
            checked={settings.launch_at_login}
            disabled={settings.portable}
            onChange={(on) => change({ launch_at_login: on })}
          />
        </Row>
        <Row label={tray}>
          <Switch label={tray} checked={settings.keep_in_tray} onChange={(on) => change({ keep_in_tray: on })} />
        </Row>
        <p className="mb-1 text-xs text-muted">
          <FormattedMessage id="settings.keepInTrayNote" />
        </p>
        <Row label={clean}>
          <Switch label={clean} checked={settings.keep_clean} onChange={(on) => change({ keep_clean: on })} />
        </Row>
        {settings.keep_clean && (
          <Row label={limit}>
            <select
              aria-label={limit}
              value={settings.clean_limit_gb}
              onChange={(e) => change({ clean_limit_gb: Number(e.target.value) })}
              className={FIELD}
            >
              {/* One from the settings file that isn't in the list stays. */}
              {[...new Set([...CLEAN_LIMITS, settings.clean_limit_gb])]
                .sort((a, b) => a - b)
                .map((count) => (
                  <option key={count} value={count}>
                    {intl.formatMessage({ id: "watch.limitGb" }, { count })}
                  </option>
                ))}
            </select>
          </Row>
        )}
        <p className="mb-1 text-xs text-muted">
          <FormattedMessage id="watch.note" />
        </p>
        <Row label={updates}>
          <Switch
            label={updates}
            checked={settings.update_check}
            disabled={settings.portable}
            onChange={(on) => change({ update_check: on })}
          />
        </Row>
        {settings.portable && (
          <p className="text-xs text-muted">
            <FormattedMessage id="settings.portableNote" />
          </p>
        )}
      </div>
      <h3 className="mt-4 mb-1 font-semibold">
        <FormattedMessage id="settings.thresholds" />
      </h3>
      <p className="mb-2 text-xs text-muted">
        <FormattedMessage id="settings.thresholdsHelp" />
      </p>
      <div className="grid gap-1">
        {THRESHOLDS.map(({ key, label }) => (
          <ThresholdField
            key={key}
            label={intl.formatMessage({ id: label })}
            // The backend always fills every threshold (the generated type only marks them optional).
            value={settings.thresholds[key] ?? 0}
            onCommit={(n) => change({ thresholds: { ...settings.thresholds, [key]: n } })}
          />
        ))}
      </div>
      {error && (
        <Notice kind="error">
          <FormattedMessage id={errorKey(SETTINGS_ERRORS, error.code, "settings.error.unknown")} />
        </Notice>
      )}
    </Card>
  );
}
