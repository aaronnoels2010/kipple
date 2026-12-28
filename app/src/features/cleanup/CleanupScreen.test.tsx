// SPDX-License-Identifier: GPL-3.0-or-later
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it } from "vitest";

import type { BatchReportView, CandidatesSummary, DuplicateGroupView, PlanView } from "../../bindings";
import { I18nProvider } from "../../i18n/I18nProvider";
import { FeedbackProvider } from "../feedback/FeedbackProvider";
import { CleanupScreen } from "./CleanupScreen";
import { candidate, item } from "./testFixtures";

const zoom = candidate(item(1, "Zoom_6.2.1.dmg", 128_400_000), "installer_old", {
  reason: "installer_app_installed",
  params: { age_days: 214 },
});
const shot = candidate(item(2, "Screenshot 1.png", 2_100_000), "screenshot_old", {
  confidence: "medium",
  params: { age_days: 200 },
});
const office = candidate(item(3, "Setup_Office.exe", 90_000_000, { is_placeholder: true }), "installer_old", {
  reason: "installer_other_os",
  params: { age_days: 500, target: "windows" },
});

const summary: CandidatesSummary = {
  detectors: [
    { detector: "duplicate", count: 1, reclaim_bytes: 3000 },
    { detector: "installer_old", count: 2, reclaim_bytes: 128_400_000 },
    { detector: "screenshot_old", count: 1, reclaim_bytes: 2_100_000 },
  ],
  count: 4,
  reclaim_bytes: 130_503_000,
};

const group = (id: number, keep: number, other: number): DuplicateGroupView => ({
  id,
  size: 3000,
  reclaim_bytes: 3000,
  copies: [
    { item: item(keep, `keep-${id}.jpg`, 3000), keep: true, in_documents: true },
    { item: item(other, `copy-${id}.jpg`, 3000), keep: false, in_documents: false },
  ],
});

const plan: PlanView = {
  id: "plan-1",
  kind: "cleanup",
  expires_at: 0,
  operations: [
    { index: 0, op: "trash", name: "Zoom_6.2.1.dmg", size: 128_400_000, new_name: null },
    { index: 1, op: "trash", name: "Screenshot 1.png", size: 2_100_000, new_name: null },
  ],
  issues: [],
  skipped: [],
  bytes: 130_500_000,
};

const report: BatchReportView = {
  batch_id: 1,
  status: "completed",
  ops_total: 2,
  done: 2, deleted: 0,
  skipped: 0,
  failed: 0,
  unknown: 0,
  bytes_done: 130_500_000,
  errors: [],
};

type Call = [string, any];

function backend(answers: Record<string, (args: any) => unknown> = {}) {
  const calls: Call[] = [];
  mockIPC(
    (cmd, args: any) => {
      calls.push([cmd, args]);
      if (answers[cmd]) return answers[cmd](args);
      switch (cmd) {
        case "get_locale":
          return "en-US";
        case "candidates_summary":
          return summary;
        case "candidates_query":
          return { candidates: [zoom, shot, office].filter((c) => !args.detector || c.detector === args.detector), next: null };
        case "detectors_status":
          return { phase: "idle", done: 0, total: null };
        case "items_get":
          return { item: zoom.item, ext: "dmg", mime: null, last_used_source: null, origin_url: "https://zoom.us", width: null, height: null, taken_at: null, camera_make: null, camera_model: null, pages: null, duration_seconds: null };
        case "plans_trash":
          return plan;
        case "plans_apply":
          return report;
        case "marks_set":
          return 1;
        case "duplicates_groups":
          return { groups: [group(10, 20, 21), group(11, 30, 31)], next: null };
        case "duplicates_keep": {
          // The group with the copy asked for kept now.
          const g = args.groupId === 10 ? group(10, 20, 21) : group(11, 30, 31);
          return { ...g, copies: g.copies.map((c) => ({ ...c, keep: c.item.id === args.itemId })) };
        }
        case "settings_get":
          return { language: "system", launch_at_login: false, keep_in_tray: false, keep_clean: false, clean_limit_gb: 20, update_check: false, thresholds: {}, keep_rule: "in_documents", portable: false, onboarding: "done" };
        case "settings_set":
          return { language: "system", launch_at_login: false, keep_in_tray: false, keep_clean: false, clean_limit_gb: 20, update_check: false, thresholds: {}, keep_rule: args.patch.keep_rule, portable: false, onboarding: "done" };
        default:
          return null;
      }
    },
    { shouldMockEvents: true },
  );
  return calls;
}

const called = (calls: Call[], cmd: string) => calls.filter(([c]) => c === cmd).map(([, a]) => a);

function renderCleanup() {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  return render(
    <I18nProvider>
      <QueryClientProvider client={client}>
        <FeedbackProvider>
          <CleanupScreen />
        </FeedbackProvider>
      </QueryClientProvider>
    </I18nProvider>,
  );
}

const option = (name: RegExp) => screen.getByRole("option", { name });
const list = () => screen.getByRole("listbox", { name: "Suggestions" });
/** Ticks a row the way the mouse does: its check mark. */
const tick = (row: HTMLElement) => fireEvent.click(row.querySelector("[data-check]")!);
const key = (target: Element, k: string, more: Record<string, unknown> = {}) => fireEvent.keyDown(target, { key: k, ...more });

function windowWidth(px: number) {
  Object.defineProperty(window, "innerWidth", { configurable: true, writable: true, value: px });
  window.dispatchEvent(new Event("resize"));
}

/** Every control on screen has an accessible name. */
function expectNamedControls() {
  for (const role of ["button", "checkbox", "combobox", "option", "listbox", "grid", "gridcell"] as const) {
    for (const el of screen.queryAllByRole(role)) expect(el, `${role}: ${el.outerHTML.slice(0, 80)}`).toHaveAccessibleName();
  }
}

beforeEach(() => windowWidth(1280));

describe("Cleanup screen", () => {
  afterEach(() => clearMocks());

  it("shows each candidate with its reason, confidence and size, and a chip per detector", async () => {
    const calls = backend();
    renderCleanup();
    expect(await screen.findByRole("option", { name: /^Zoom_6\.2\.1\.dmg, Installer, 214 days old · the app appears to be installed, High confidence, 128\.4 MB$/ })).toBeInTheDocument();
    expect(option(/Screenshot 1\.png, Screenshot, 200 days old, Medium confidence/)).toBeInTheDocument();
    expect(list()).toHaveAttribute("aria-multiselectable", "true");
    const chips = screen.getByRole("group", { name: "Kinds of clutter" });
    expect(within(chips).getByRole("button", { name: /All suggestions 4 · 130\.5 MB/ })).toHaveAttribute("aria-pressed", "true");
    expectNamedControls();
    fireEvent.click(within(chips).getByRole("button", { name: /Old screenshots/ }));
    await waitFor(() => expect(called(calls, "candidates_query").map((a) => a.detector)).toContain("screenshot_old"));
    await waitFor(() => expect(screen.queryByRole("option", { name: /Zoom/ })).toBeNull());
  });

  it("disables placeholder rows: shown, never selectable", async () => {
    backend();
    renderCleanup();
    const office = await screen.findByRole("option", { name: /^Setup_Office\.exe, Online only, Installer for Windows, 500 days old$/ });
    expect(office).toHaveAttribute("aria-disabled", "true");
    tick(office);
    expect(office).toHaveAttribute("aria-selected", "false");
    fireEvent.click(screen.getByRole("checkbox", { name: "Select all shown" }));
    expect(office).toHaveAttribute("aria-selected", "false");
    expect(option(/Zoom/)).toHaveAttribute("aria-selected", "true");
    expect(screen.getByText("2 selected")).toBeInTheDocument();
  });

  it("trashes the selection through a dry run with a line per detector, then reminds about the Trash", async () => {
    const calls = backend();
    renderCleanup();
    tick(await screen.findByRole("option", { name: /Zoom_6\.2\.1\.dmg,/ }));
    tick(option(/Screenshot 1\.png,/));
    expect(screen.getByText("2 selected")).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Move 2 to Trash" }));
    const dialog = await screen.findByRole("dialog", { name: "Move to Trash" });
    expect(called(calls, "plans_trash")).toEqual([{ itemIds: [1, 2] }]);
    const lines = within(dialog).getByRole("list", { name: "By kind of clutter" });
    expect(within(lines).getAllByRole("listitem").map((li) => li.textContent)).toEqual([
      "Old installers1 file · 128.4 MB",
      "Old screenshots1 file · 2.1 MB",
    ]);
    expect(within(dialog).getByText(/Nothing changes until you confirm/)).toBeInTheDocument();
    expect(called(calls, "plans_apply")).toEqual([]);
    fireEvent.click(within(dialog).getByRole("button", { name: "Move 2 to Trash" }));
    expect(await screen.findByText("2 files moved to the Trash (130.5 MB)")).toBeInTheDocument();
    expect(screen.getByText("They still take up space until you empty the Trash.")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Undo" })).toBeInTheDocument();
    expect(called(calls, "plans_apply")).toHaveLength(1);
    expect(screen.queryByText("2 selected")).toBeNull();
  });

  it("previews a candidate with its reason box and metadata, and can never suggest it again", async () => {
    const calls = backend();
    renderCleanup();
    fireEvent.click(await screen.findByRole("option", { name: /Zoom_6\.2\.1\.dmg,/ }));
    const pane = screen.getByRole("complementary", { name: "Suggestion details" });
    expect(within(pane).getByText("High confidence")).toBeInTheDocument();
    expect(await within(pane).findByText("https://zoom.us")).toBeInTheDocument();
    expect(screen.queryByRole("dialog")).toBeNull();
    fireEvent.click(within(pane).getByRole("button", { name: "Never suggest" }));
    await waitFor(() => expect(called(calls, "marks_set")).toEqual([{ kind: "never_suggest", target: { scope: "file", item_id: 1 } }]));
  });

  it("keeps the selection: each is pinned", async () => {
    const calls = backend();
    renderCleanup();
    tick(await screen.findByRole("option", { name: /Zoom_6\.2\.1\.dmg,/ }));
    const keep = screen.getByRole("button", { name: "Keep" });
    expect(keep).toHaveAttribute("aria-keyshortcuts", "K");
    fireEvent.click(keep);
    await waitFor(() => expect(called(calls, "marks_set")).toEqual([{ kind: "pinned", target: { scope: "file", item_id: 1 } }]));
  });

  it("shows the happy hen when there is nothing to clean up", async () => {
    backend({ candidates_summary: () => ({ detectors: [], count: 0, reclaim_bytes: 0 }) });
    renderCleanup();
    expect(await screen.findByRole("heading", { name: "Not a speck of kipple." })).toBeInTheDocument();
  });
});

describe("Cleanup from the keyboard", () => {
  afterEach(() => clearMocks());

  it("moves through the list with the arrow keys, Home and End, and the preview follows", async () => {
    backend();
    renderCleanup();
    await screen.findByRole("option", { name: /Zoom/ });
    const box = list();
    expect(box).toHaveAttribute("tabindex", "0");
    box.focus();
    key(box, "ArrowDown");
    expect(box).toHaveAttribute("aria-activedescendant", option(/Zoom/).id);
    const pane = screen.getByRole("complementary", { name: "Suggestion details" });
    expect(within(pane).getByText("High confidence")).toBeInTheDocument();
    key(box, "ArrowDown");
    expect(box).toHaveAttribute("aria-activedescendant", option(/Screenshot 1/).id);
    expect(within(pane).getByText("Medium confidence")).toBeInTheDocument();
    key(box, "End");
    expect(box).toHaveAttribute("aria-activedescendant", option(/Setup_Office/).id);
    key(box, "Home");
    expect(box).toHaveAttribute("aria-activedescendant", option(/Zoom/).id);
  });

  it("ticks the current row with Enter, all rows but placeholders with Ctrl+A, and trashes with Delete", async () => {
    const calls = backend();
    renderCleanup();
    await screen.findByRole("option", { name: /Zoom/ });
    const box = list();
    key(box, "ArrowDown");
    key(box, "Enter");
    expect(option(/Zoom/)).toHaveAttribute("aria-selected", "true");
    key(box, "Enter");
    expect(option(/Zoom/)).toHaveAttribute("aria-selected", "false");
    key(box, "End");
    key(box, "Enter");
    expect(option(/Setup_Office/)).toHaveAttribute("aria-selected", "false");
    key(box, "a", { ctrlKey: true });
    expect(screen.getByText("2 selected")).toBeInTheDocument();
    key(box, "Delete");
    await screen.findByRole("dialog", { name: "Move to Trash" });
    expect(called(calls, "plans_trash")).toEqual([{ itemIds: [1, 2] }]);
  });

  it("trashes the current row with Delete when nothing is ticked", async () => {
    const calls = backend();
    renderCleanup();
    await screen.findByRole("option", { name: /Zoom/ });
    key(list(), "ArrowDown");
    key(list(), "ArrowDown");
    key(list(), "Delete");
    await screen.findByRole("dialog", { name: "Move to Trash" });
    expect(called(calls, "plans_trash")).toEqual([{ itemIds: [2] }]);
  });

  it("keeps with K and never suggests with P: the ticked rows, else the current one", async () => {
    const calls = backend();
    renderCleanup();
    await screen.findByRole("option", { name: /Zoom/ });
    const box = list();
    key(box, "ArrowDown");
    key(box, "k");
    await waitFor(() => expect(called(calls, "marks_set")).toEqual([{ kind: "pinned", target: { scope: "file", item_id: 1 } }]));
    // The current row moves on past what was kept.
    expect(box).toHaveAttribute("aria-activedescendant", option(/Screenshot 1/).id);
    key(box, "P");
    await waitFor(() => expect(called(calls, "marks_set")).toHaveLength(2));
    expect(called(calls, "marks_set")[1]).toEqual({ kind: "never_suggest", target: { scope: "file", item_id: 2 } });
    key(box, "Home");
    key(box, "Enter");
    key(box, "ArrowDown");
    key(box, "Enter");
    key(box, "K");
    await waitFor(() => expect(called(calls, "marks_set")).toHaveLength(4));
    expect(called(calls, "marks_set").slice(2)).toEqual([
      { kind: "pinned", target: { scope: "file", item_id: 1 } },
      { kind: "pinned", target: { scope: "file", item_id: 2 } },
    ]);
  });

  it("leaves K and P alone in a text field and with a modifier (Ctrl/⌘K is Search)", async () => {
    const calls = backend();
    const { container } = renderCleanup();
    await screen.findByRole("option", { name: /Zoom/ });
    key(list(), "ArrowDown");
    key(list(), "k", { ctrlKey: true });
    key(list(), "k", { metaKey: true });
    key(list(), "p", { altKey: true });
    const field = document.createElement("textarea");
    const input = document.createElement("input");
    container.firstElementChild!.append(field, input);
    key(field, "k");
    key(input, "p");
    key(field, "Delete");
    await new Promise((r) => setTimeout(r, 50));
    expect(called(calls, "marks_set")).toEqual([]);
    expect(called(calls, "plans_trash")).toEqual([]);
  });
});

describe("Cleanup below 1100 px", () => {
  afterEach(() => clearMocks());

  it("turns the preview into an overlay that Space toggles and Escape closes, giving focus back", async () => {
    backend();
    windowWidth(1000);
    renderCleanup();
    await screen.findByRole("option", { name: /Zoom/ });
    expect(screen.queryByRole("complementary", { name: "Suggestion details" })).toBeNull();
    const box = list();
    box.focus();
    key(box, "ArrowDown");
    expect(screen.queryByRole("dialog")).toBeNull();
    key(box, " ");
    const overlay = await screen.findByRole("dialog", { name: "Suggestion details" });
    expect(overlay).toHaveAttribute("aria-modal", "true");
    await waitFor(() => expect(overlay).toContainElement(document.activeElement as HTMLElement));
    expect(within(overlay).getByText("High confidence")).toBeInTheDocument();
    expectNamedControls();
    key(document.activeElement!, "Escape");
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    await waitFor(() => expect(document.activeElement).toBe(list()));
    key(list(), " ");
    const again = await screen.findByRole("dialog", { name: "Suggestion details" });
    key(again, " ");
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  });

  it("opens the overlay for a clicked row, and goes back to the side pane when the window widens", async () => {
    backend();
    windowWidth(1000);
    renderCleanup();
    fireEvent.click(await screen.findByRole("option", { name: /Screenshot 1/ }));
    const overlay = await screen.findByRole("dialog", { name: "Suggestion details" });
    expect(within(overlay).getByText("Medium confidence")).toBeInTheDocument();
    fireEvent.click(within(overlay).getByRole("button", { name: "Close quick look" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    windowWidth(1280);
    expect(await screen.findByRole("complementary", { name: "Suggestion details" })).toHaveTextContent("Medium confidence");
  });
});

describe("Duplicate resolver", () => {
  afterEach(() => clearMocks());

  async function openResolver() {
    fireEvent.click(await screen.findByRole("button", { name: /Duplicates 1/ }));
    return screen.findByRole("grid", { name: "Groups of duplicates" });
  }

  it("shows the copies side by side with a Keep marker, and keeps another copy on request", async () => {
    const calls = backend();
    renderCleanup();
    const groups = await openResolver();
    const first = within(groups).getAllByRole("row")[0]!;
    expect(first).toHaveAccessibleName(/2 identical copies/);
    expect(within(first).getByText("Keep").closest('[role="gridcell"]')).toHaveTextContent("keep-10.jpg");
    expectNamedControls();
    fireEvent.click(within(first).getByRole("button", { name: "Keep this one: copy-10.jpg" }));
    await waitFor(() => expect(called(calls, "duplicates_keep")).toEqual([{ groupId: 10, itemId: 21 }]));
    await waitFor(() => expect(within(first).getByText("Keep").closest('[role="gridcell"]')).toHaveTextContent("copy-10.jpg"));
  });

  it("sets the keep rule for every group", async () => {
    const calls = backend();
    renderCleanup();
    await openResolver();
    const select = screen.getByRole("combobox", { name: "Keep:" });
    await waitFor(() => expect(select).not.toBeDisabled());
    fireEvent.change(select, { target: { value: "oldest" } });
    await waitFor(() => expect(called(calls, "settings_set").map((a) => a.patch.keep_rule)).toEqual(["oldest"]));
  });

  it("resolves the groups chosen together: their extra copies go to the Trash in one plan", async () => {
    const calls = backend();
    renderCleanup();
    await openResolver();
    fireEvent.click(screen.getByRole("checkbox", { name: "Select all groups shown" }));
    expect(screen.getByText("2 groups, 2 copies to remove")).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Move 2 to Trash" }));
    const dialog = await screen.findByRole("dialog", { name: "Move to Trash" });
    expect(called(calls, "plans_trash")).toEqual([{ itemIds: [21, 31] }]);
    expect(within(within(dialog).getByRole("list", { name: "By kind of clutter" })).getByText("Duplicates")).toBeInTheDocument();
  });

  it("is one tab stop: the arrow keys move between groups and copies, K keeps the focused copy, P never suggests it", async () => {
    const calls = backend();
    renderCleanup();
    const grid = await openResolver();
    const firstBox = within(grid).getAllByRole("checkbox", { name: "Choose this group of 2 copies" })[0]!;
    expect([...grid.querySelectorAll('[tabindex="0"]')]).toEqual([firstBox]);
    firstBox.focus();
    key(firstBox, "ArrowRight");
    const kept = within(grid).getAllByRole("gridcell").find((c) => c.textContent?.includes("keep-10.jpg"))!;
    expect(document.activeElement).toBe(kept);
    key(kept, "ArrowRight");
    expect(document.activeElement).toBe(within(grid).getByRole("button", { name: "Keep this one: copy-10.jpg" }));
    key(document.activeElement!, "ArrowDown");
    expect(document.activeElement).toBe(within(grid).getByRole("button", { name: "Keep this one: copy-11.jpg" }));
    expect(grid.querySelectorAll('[tabindex="0"]')).toHaveLength(1);
    key(document.activeElement!, "Home");
    expect(document.activeElement).toBe(within(grid).getAllByRole("checkbox")[1]);
    key(document.activeElement!, "End");
    key(document.activeElement!, "k");
    await waitFor(() => expect(called(calls, "duplicates_keep")).toEqual([{ groupId: 11, itemId: 31 }]));
    key(document.activeElement!, "ArrowUp");
    key(document.activeElement!, "ArrowLeft");
    key(document.activeElement!, "p");
    await waitFor(() => expect(called(calls, "marks_set")).toEqual([{ kind: "never_suggest", target: { scope: "file", item_id: 20 } }]));
  });

  it("leaves K alone in the keep rule select and with a modifier", async () => {
    const calls = backend();
    renderCleanup();
    const grid = await openResolver();
    key(screen.getByRole("combobox", { name: "Keep:" }), "k");
    const cell = within(grid).getByRole("button", { name: "Keep this one: copy-10.jpg" });
    key(cell, "k", { ctrlKey: true });
    await new Promise((r) => setTimeout(r, 50));
    expect(called(calls, "duplicates_keep")).toEqual([]);
    expect(called(calls, "marks_set")).toEqual([]);
  });
});
