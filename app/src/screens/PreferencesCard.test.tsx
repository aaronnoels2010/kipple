// SPDX-License-Identifier: GPL-3.0-or-later
import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";

import { I18nProvider } from "../i18n/I18nProvider";
import { PreferencesCard } from "./PreferencesCard";

afterEach(() => clearMocks());

const THRESHOLDS = { installer_age_days: 30, screenshot_age_days: 30, large_file_mb: 500, large_old_months: 12 };

function setup({ portable = false, setError }: { portable?: boolean; setError?: string } = {}) {
  const sets: unknown[] = [];
  mockIPC((cmd, args) => {
    if (cmd === "get_locale") return "en";
    if (cmd === "settings_get")
      return { language: "system", launch_at_login: false, keep_in_tray: false, keep_clean: false, clean_limit_gb: 20, update_check: false, thresholds: THRESHOLDS, portable };
    if (cmd === "settings_set") {
      sets.push((args as { patch: unknown }).patch);
      if (setError) throw { code: setError, params: {} };
      return { language: "nl", launch_at_login: true, keep_in_tray: false, keep_clean: false, clean_limit_gb: 20, update_check: false, thresholds: THRESHOLDS, portable };
    }
    return null;
  });
  render(
    <I18nProvider>
      <PreferencesCard />
    </I18nProvider>,
  );
  return sets;
}

describe("Preferences", () => {
  it("sends only the changed setting", async () => {
    const sets = setup();
    fireEvent.click(await screen.findByRole("switch", { name: "Start Kipple when I log in" }));
    await waitFor(() => expect(sets).toHaveLength(1));
    expect(sets[0]).toEqual({ language: null, launch_at_login: true, keep_in_tray: null, keep_clean: null, clean_limit_gb: null, update_check: null, thresholds: null, onboarding: null, keep_rule: null });
  });

  it("turns the menu bar or tray icon on, and says so when the system can't show one", async () => {
    const sets = setup({ setError: "settings_tray_failed" });
    const tray = await screen.findByRole("switch", { name: /^Keep Kipple in the (menu bar|system tray)$/ });
    fireEvent.click(tray);
    expect(await screen.findByText(/Your system couldn't show the icon/)).toBeInTheDocument();
    expect(sets[0]).toMatchObject({ keep_in_tray: true, launch_at_login: null });
    expect(tray).not.toBeChecked();
  });

  it("switches Keep my disk clean on, without a limit to choose before that", async () => {
    const sets = setup();
    const clean = await screen.findByRole("switch", { name: "Keep my disk clean" });
    expect(screen.queryByRole("combobox", { name: "Tell me from" })).toBeNull();
    fireEvent.click(clean);
    await waitFor(() => expect(sets[0]).toMatchObject({ keep_clean: true, keep_in_tray: null, clean_limit_gb: null }));
  });

  it("sends a changed threshold on blur, with the others unchanged", async () => {
    const sets = setup();
    const field = await screen.findByLabelText("Old screenshot after (days)");
    fireEvent.change(field, { target: { value: "7" } });
    fireEvent.blur(field);
    await waitFor(() => expect(sets).toHaveLength(1));
    expect(sets[0]).toMatchObject({ thresholds: { ...THRESHOLDS, screenshot_age_days: 7 } });
  });

  it("restores a threshold that is not a number without asking the backend", async () => {
    const sets = setup();
    const field = await screen.findByLabelText("Large file unused for (months)");
    fireEvent.change(field, { target: { value: "" } });
    fireEvent.blur(field);
    expect(sets).toHaveLength(0);
    expect(field).toHaveValue(12);
  });

  it("disables the login and update switches in portable mode and says why", async () => {
    setup({ portable: true });
    expect(await screen.findByRole("switch", { name: "Check for updates" })).toBeDisabled();
    expect(screen.getByRole("switch", { name: "Start Kipple when I log in" })).toBeDisabled();
    expect(screen.getByText(/portable mode/)).toBeInTheDocument();
  });

  it("shows a translated message for a backend error code", async () => {
    setup({ setError: "settings_autostart_failed" });
    fireEvent.click(await screen.findByRole("switch", { name: "Start Kipple when I log in" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("could not change the login entry");
  });
});
