// SPDX-License-Identifier: GPL-3.0-or-later
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";

import type { BatchReportView, LocationView, TidyPreview } from "../../bindings";
import { I18nProvider } from "../../i18n/I18nProvider";
import { TidyScreen } from "./TidyScreen";

const downloads: LocationView = {
  id: 1,
  kind: "downloads",
  path: "/Users/zoe/Downloads",
  enabled: true,
  online: true,
  in_sync_root: false,
  can_trash: true,
};

const preview: TidyPreview = {
  plan: { id: "plan-1", kind: "tidy", expires_at: 0, operations: [], issues: [], skipped: [], bytes: 10 },
  folders: [
    { depth: 0, name: "2026", is_new: true, total: 2, files: [], files_more: 0 },
    { depth: 1, name: "03", is_new: true, total: 2, files: ["a.zip", "b.zip"], files_more: 0 },
  ],
  moves: 2,
  skipped: [{ code: "hidden", count: 1, names: [".secret"] }],
};

const report: BatchReportView = {
  batch_id: 1,
  status: "completed",
  ops_total: 3,
  done: 2, deleted: 0,
  skipped: 0,
  failed: 0,
  unknown: 0,
  bytes_done: 10,
  errors: [],
};

type Call = [string, any];

function backend(answers: { tidy?: unknown; apply?: unknown } = {}) {
  const calls: Call[] = [];
  mockIPC(
    (cmd, args) => {
      calls.push([cmd, args]);
      if (cmd === "get_locale") return "en-US";
      if (cmd === "locations_list") return [downloads];
      if (cmd === "plans_tidy") return answers.tidy ?? preview;
      if (cmd === "plans_apply") return answers.apply ?? report;
      return null;
    },
    { shouldMockEvents: true },
  );
  return calls;
}

const called = (calls: Call[], cmd: string) => calls.filter(([c]) => c === cmd).map(([, a]) => a);

function renderTidy() {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  return render(
    <I18nProvider>
      <QueryClientProvider client={client}>
        <TidyScreen />
      </QueryClientProvider>
    </I18nProvider>,
  );
}

describe("Tidy screen", () => {
  afterEach(() => clearMocks());

  it("shows the result as a folder tree before anything moves, with the folder names of the language", async () => {
    const calls = backend();
    renderTidy();
    fireEvent.click(await screen.findByRole("radio", { name: /Archive by year and month/ }));
    const tree = await screen.findByRole("tree", { name: "Result of the tidy" });
    expect(tree).toHaveTextContent("2026");
    expect(screen.getByRole("status", { name: "" })).toBeDefined();
    expect(screen.getByText("2 files move into 2 folders.")).toBeDefined();
    const [args] = called(calls, "plans_tidy");
    expect(args).toMatchObject({ locationId: 1, preset: "archive_by_date" });
    expect(args.folders).toContainEqual({ category: "pdfs", name: "PDFs" });
    expect(called(calls, "plans_apply")).toEqual([]);
    expect(screen.getByText(/1 hidden file/)).toBeDefined();
  });

  it("makes the presets one Tab stop that the arrow keys move through, choosing as they go", async () => {
    const calls = backend();
    renderTidy();
    const radios = await screen.findAllByRole("radio");
    expect(radios.map((r) => r.tabIndex)).toEqual([0, -1, -1]);
    radios[0]!.focus();
    fireEvent.keyDown(radios[0]!, { key: "ArrowRight" });
    expect(radios[1]).toHaveFocus();
    await waitFor(() => expect(radios[1]).toHaveAttribute("aria-checked", "true"));
    expect(radios.map((r) => r.tabIndex)).toEqual([-1, 0, -1]);
    expect(called(calls, "plans_tidy").at(-1)).toMatchObject({ preset: "archive_by_date" });
    fireEvent.keyDown(radios[1]!, { key: "End" });
    await waitFor(() => expect(radios[2]).toHaveAttribute("aria-checked", "true"));
    expect(radios[2]).toHaveFocus();
  });

  it("puts the focus on Tidy again once the Move button it was on is gone", async () => {
    backend();
    renderTidy();
    fireEvent.click(await screen.findByRole("radio", { name: /Archive by year and month/ }));
    const move = await screen.findByRole("button", { name: "Move 2 files" });
    move.focus();
    fireEvent.click(move);
    expect(await screen.findByRole("button", { name: "Tidy again" })).toHaveFocus();
  });

  it("walks the tree with the arrow keys and closes and opens a folder", async () => {
    backend();
    renderTidy();
    fireEvent.click(await screen.findByRole("radio", { name: /Archive by year and month/ }));
    const year = await screen.findByRole("treeitem", { name: /2026/ });
    expect(year.getAttribute("aria-expanded")).toBe("true");
    const month = screen.getByRole("treeitem", { name: /03/ });
    expect(month.getAttribute("aria-level")).toBe("2");
    year.focus();
    fireEvent.keyDown(year, { key: "ArrowLeft" });
    expect(year.getAttribute("aria-expanded")).toBe("false");
    expect(screen.queryByRole("treeitem", { name: /03/ })).toBeNull();
    fireEvent.keyDown(year, { key: "ArrowRight" });
    expect(year.getAttribute("aria-expanded")).toBe("true");
    fireEvent.keyDown(year, { key: "ArrowDown" });
    expect(document.activeElement).toBe(screen.getByRole("treeitem", { name: /03/ }));
  });

  it("applies the stored plan by its token and reports what moved", async () => {
    const calls = backend();
    renderTidy();
    fireEvent.click(await screen.findByRole("radio", { name: /Archive by year and month/ }));
    fireEvent.click(await screen.findByRole("button", { name: "Move 2 files" }));
    expect(await screen.findByText("Moved 2 files.")).toBeDefined();
    expect(called(calls, "plans_apply")).toEqual([{ planId: "plan-1", resolutions: [], consent: null }]);
  });

  it("asks for confirmation when the plan is bigger than allowed, then applies with it", async () => {
    let first = true;
    const calls: Call[] = [];
    mockIPC(
      (cmd, args) => {
        calls.push([cmd, args]);
        if (cmd === "get_locale") return "en-US";
        if (cmd === "locations_list") return [downloads];
        if (cmd === "plans_tidy") return preview;
        if (cmd === "plans_apply") {
          if (first) {
            first = false;
            throw { code: "plan_needs_confirmation", params: { ops: 400 } };
          }
          return report;
        }
        return null;
      },
      { shouldMockEvents: true },
    );
    renderTidy();
    fireEvent.click(await screen.findByRole("radio", { name: /Archive by year and month/ }));
    fireEvent.click(await screen.findByRole("button", { name: "Move 2 files" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("400");
    fireEvent.click(screen.getByRole("button", { name: "Confirm and move" }));
    await screen.findByText("Moved 2 files.");
    expect(called(calls, "plans_apply")[1].consent).toEqual({ confirmed: true, delete_permanently: null });
  });

  it("says so when nothing would move, and shows why", async () => {
    backend({ tidy: { plan: null, folders: [], moves: 0, skipped: [{ code: "missing_date", count: 3, names: ["x"] }] } });
    renderTidy();
    fireEvent.click(await screen.findByRole("radio", { name: /Photos by date taken/ }));
    expect(await screen.findByText(/Nothing to move/)).toBeDefined();
    expect(screen.getByText(/3 files without a usable date/)).toBeDefined();
    expect(screen.queryByRole("button", { name: /Move/ })).toBeNull();
  });

  it("discards the stored plan when the user discards it", async () => {
    const calls = backend();
    renderTidy();
    fireEvent.click(await screen.findByRole("radio", { name: /Sort by type/ }));
    fireEvent.click(await screen.findByRole("button", { name: "Discard" }));
    await waitFor(() => expect(called(calls, "plans_discard")).toEqual([{ planId: "plan-1" }]));
    expect(screen.queryByRole("tree")).toBeNull();
  });
});
