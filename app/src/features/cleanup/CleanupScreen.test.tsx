// SPDX-License-Identifier: GPL-3.0-or-later
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";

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
  done: 2,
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
          // The other copy is kept now.
          const g = group(10, 20, 21);
          return { ...g, copies: g.copies.map((c) => ({ ...c, keep: !c.keep })) };
        }
        case "settings_get":
          return { language: "system", launch_at_login: false, update_check: false, thresholds: {}, keep_rule: "in_documents", portable: false, onboarding: "done" };
        case "settings_set":
          return { language: "system", launch_at_login: false, update_check: false, thresholds: {}, keep_rule: args.patch.keep_rule, portable: false, onboarding: "done" };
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

const row = (name: RegExp) => screen.getByRole("button", { name });

describe("Cleanup screen", () => {
  afterEach(() => clearMocks());

  it("shows each candidate with its reason, confidence and size, and a chip per detector", async () => {
    const calls = backend();
    renderCleanup();
    expect(await screen.findByRole("button", { name: /Zoom_6\.2\.1\.dmg, Installer, 214 days old · the app appears to be installed, High confidence, 128\.4 MB/ })).toBeInTheDocument();
    expect(row(/Screenshot 1\.png, Screenshot, 200 days old, Medium confidence/)).toBeInTheDocument();
    const chips = screen.getByRole("group", { name: "Kinds of clutter" });
    expect(within(chips).getByRole("button", { name: /All suggestions 4 · 130\.5 MB/ })).toHaveAttribute("aria-pressed", "true");
    fireEvent.click(within(chips).getByRole("button", { name: /Old screenshots/ }));
    await waitFor(() => expect(called(calls, "candidates_query").map((a) => a.detector)).toContain("screenshot_old"));
    await waitFor(() => expect(screen.queryByRole("button", { name: /Zoom/ })).toBeNull());
  });

  it("disables placeholder rows: shown, never selectable", async () => {
    backend();
    renderCleanup();
    const office = await screen.findByRole("button", { name: /Setup_Office\.exe, Installer for Windows, 500 days old, .*Online only/ });
    expect(office.closest('[role="listitem"]')).toHaveAttribute("aria-disabled", "true");
    expect(screen.getByRole("checkbox", { name: "Select Setup_Office.exe" })).toBeDisabled();
    fireEvent.click(screen.getByRole("checkbox", { name: "Select all shown" }));
    expect(screen.getByRole("checkbox", { name: "Select Setup_Office.exe" })).not.toBeChecked();
    expect(screen.getByText("2 selected")).toBeInTheDocument();
  });

  it("trashes the selection through a dry run with a line per detector, then reminds about the Trash", async () => {
    const calls = backend();
    renderCleanup();
    fireEvent.click(await screen.findByRole("checkbox", { name: "Select Zoom_6.2.1.dmg" }));
    fireEvent.click(screen.getByRole("checkbox", { name: "Select Screenshot 1.png" }));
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
    fireEvent.click(await screen.findByRole("button", { name: /Zoom_6\.2\.1\.dmg,/ }));
    const pane = screen.getByRole("complementary", { name: "Suggestion details" });
    expect(within(pane).getByText("High confidence")).toBeInTheDocument();
    expect(await within(pane).findByText("https://zoom.us")).toBeInTheDocument();
    fireEvent.click(within(pane).getByRole("button", { name: "Never suggest" }));
    await waitFor(() => expect(called(calls, "marks_set")).toEqual([{ kind: "never_suggest", target: { scope: "file", item_id: 1 } }]));
  });

  it("keeps the selection: each is pinned", async () => {
    const calls = backend();
    renderCleanup();
    fireEvent.click(await screen.findByRole("checkbox", { name: "Select Zoom_6.2.1.dmg" }));
    fireEvent.click(screen.getByRole("button", { name: "Keep" }));
    await waitFor(() => expect(called(calls, "marks_set")).toEqual([{ kind: "pinned", target: { scope: "file", item_id: 1 } }]));
  });

  it("shows the happy hen when there is nothing to clean up", async () => {
    backend({ candidates_summary: () => ({ detectors: [], count: 0, reclaim_bytes: 0 }) });
    renderCleanup();
    expect(await screen.findByRole("heading", { name: "Not a speck of kipple." })).toBeInTheDocument();
  });
});

describe("Duplicate resolver", () => {
  afterEach(() => clearMocks());

  async function openResolver() {
    fireEvent.click(await screen.findByRole("button", { name: /Duplicates 1/ }));
    return screen.findByRole("list", { name: "Groups of duplicates" });
  }

  it("shows the copies side by side with a Keep marker, and keeps another copy on request", async () => {
    const calls = backend();
    renderCleanup();
    const groups = await openResolver();
    const first = within(groups).getAllByRole("listitem")[0]!;
    expect(within(first).getByText("2 identical copies")).toBeInTheDocument();
    expect(within(first).getByText("Keep").closest("div")).toHaveTextContent("keep-10.jpg");
    fireEvent.click(within(first).getByRole("button", { name: "Keep copy-10.jpg" }));
    await waitFor(() => expect(called(calls, "duplicates_keep")).toEqual([{ groupId: 10, itemId: 21 }]));
    await waitFor(() => expect(within(first).getByText("Keep").closest("div")).toHaveTextContent("copy-10.jpg"));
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
});
