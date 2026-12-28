// SPDX-License-Identifier: GPL-3.0-or-later
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";

import type { AppView } from "../../bindings";
import { I18nProvider } from "../../i18n/I18nProvider";
import { AppsScreen } from "./AppsScreen";

const app = (id: string, name: string, extra: Partial<AppView> = {}): AppView => ({
  id,
  name,
  version: "1.0",
  bytes: null,
  measurable: true,
  last_used: null,
  can_reveal: true,
  ...extra,
});

function renderApps(answers: Record<string, () => unknown>) {
  const calls: [string, unknown][] = [];
  mockIPC(
    (cmd, args) => {
      calls.push([cmd, args]);
      if (cmd === "get_locale") return "en-US";
      return answers[cmd]?.() ?? (cmd === "apps_startup" || cmd === "apps_sizes" ? [] : null);
    },
    { shouldMockEvents: true },
  );
  render(
    <I18nProvider>
      <QueryClientProvider client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}>
        <AppsScreen />
      </QueryClientProvider>
    </I18nProvider>,
  );
  return calls;
}

const names = () =>
  within(screen.getByRole("region", { name: "Installed apps" }))
    .getAllByRole("listitem")
    .map((li) => li.querySelector("[title]")?.textContent);

describe("Apps", () => {
  afterEach(() => clearMocks());

  it("measures the sizes, sorts by them, and shows an app by its ID", async () => {
    const calls = renderApps({
      apps_list: () => [app("a", "Alpha", { last_used: 0 }), app("b", "Beta", { last_used: Date.now() }), app("c", "Gamma")],
      apps_sizes: () => [
        { id: "a", bytes: 1_000_000 },
        { id: "b", bytes: 9_000_000 },
      ],
    });
    await screen.findByText("9 MB");
    expect(names()).toEqual(["Beta", "Alpha", "Gamma"]);
    expect(screen.getByText("10 MB")).toBeInTheDocument();
    expect(screen.getByText("Size unknown")).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Show Alpha in its folder" }));
    await waitFor(() => expect(calls).toContainEqual(["apps_reveal", { id: "a" }]));
    // Only an app with an old record counts as unused.
    fireEvent.click(screen.getByRole("button", { name: "Not used lately" }));
    expect(names()).toEqual(["Alpha"]);
  });

  it("closes a running app only after a yes, by force only after a second one, and says when it can't", async () => {
    const use = (name: string, closable: boolean) => ({ name, memory: 1e9, cpu: 1, processes: 2, closable });
    const answers = [false, "refused"];
    const calls = renderApps({
      apps_list: () => [app("a", "Alpha")],
      apps_activity: () => ({ memory_total: 16e9, memory_used: 1e9, cpu: 1, apps: [use("Editor", true), use("Finder", false)] }),
      apps_close: () => {
        if (answers.shift() === "refused") throw { code: "app_close_refused", params: {} };
        return false;
      },
    });
    const closes = () => calls.filter(([cmd]) => cmd === "apps_close").map(([, args]) => args);
    fireEvent.click(await screen.findByRole("button", { name: "Close Editor…" }));
    expect(screen.queryByRole("button", { name: "Close Finder…" })).toBeNull();
    expect(closes()).toEqual([]);
    fireEvent.click(within(screen.getByRole("dialog")).getByRole("button", { name: "Close" }));
    fireEvent.click(await screen.findByRole("button", { name: "Force close" }));
    expect(await screen.findByText(/^Kipple couldn't close Editor/)).toBeInTheDocument();
    expect(closes()).toEqual([
      { name: "Editor", force: false },
      { name: "Editor", force: true },
    ]);
  });

  it("gives no total before the apps are measured, and says when none could be", async () => {
    let fail: (reason: unknown) => void = () => {};
    renderApps({ apps_list: () => [app("a", "Alpha")], apps_sizes: () => new Promise((_, reject) => (fail = reject)) });
    await screen.findByText("Alpha");
    await waitFor(() => expect(screen.getAllByText("Measuring…")).toHaveLength(2));
    expect(screen.queryByText("0 B")).toBeNull();
    fail({ code: "apps_unavailable", params: {} });
    expect(await screen.findByText("Kipple couldn't measure some apps.")).toBeInTheDocument();
    expect(screen.getAllByText("Size unknown")).toHaveLength(2);
  });

  it("doesn't talk about use where the system doesn't know it, and measures nothing it was told", async () => {
    const calls = renderApps({ apps_list: () => [app("a", "Alpha", { bytes: 2_000_000, measurable: false, can_reveal: false })] });
    await screen.findByText("Alpha");
    expect(screen.queryByRole("button", { name: "Not used lately" })).toBeNull();
    expect(screen.queryByText("No record of use")).toBeNull();
    expect(screen.queryByRole("button", { name: /^Show Alpha/ })).toBeNull();
    expect(calls.map(([cmd]) => cmd)).not.toContain("apps_sizes");
  });

  it("lists what starts with the computer, and which are off", async () => {
    renderApps({
      apps_list: () => [],
      apps_startup: () => [
        { id: "1", name: "Old helper", enabled: false, everyone: false },
        { id: "2", name: "Sync", enabled: true, everyone: true },
      ],
    });
    const region = await screen.findByRole("region", { name: "Starts with your computer" });
    const rows = await within(region).findAllByRole("listitem");
    expect(rows.map((r) => r.textContent)).toEqual(["SyncEvery user", "Old helperOff"]);
  });

  it("says so when the apps can't be read", async () => {
    renderApps({
      apps_list: () => {
        throw { code: "apps_unavailable", params: {} };
      },
    });
    expect(await screen.findByRole("alert")).toHaveTextContent("Kipple couldn't list your apps.");
  });
});
