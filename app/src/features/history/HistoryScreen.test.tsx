// SPDX-License-Identifier: GPL-3.0-or-later
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";

import type { HistoryBatch, HistoryEntry, UndoReportView } from "../../bindings";
import { I18nProvider } from "../../i18n/I18nProvider";
import { FeedbackProvider } from "../feedback/FeedbackProvider";
import { HistoryScreen } from "./HistoryScreen";

afterEach(() => clearMocks());

const now = new Date();
const today = new Date(now.getFullYear(), now.getMonth(), now.getDate(), 9, 30).getTime();
const older = new Date(2025, 0, 6, 14, 0).getTime();

function batch(id: number, at: number, more: Partial<HistoryBatch> = {}): HistoryBatch {
  return { id, source: "cleanup", status: "completed", created_at: at, op_count: 2, bytes: 2000, done: 2, failed: 0, skipped: 0, unknown: 0, pending: 0, undoes: null, ...more };
}

const BATCHES = [
  batch(3, today),
  batch(2, today, { source: "rename", status: "interrupted", done: 1, pending: 1 }),
  batch(1, older, { source: "tidy", status: "partial", done: 1, skipped: 1 }),
];

const ENTRIES: HistoryEntry[] = [
  { id: 10, operation: 0, op: "trash", name: "a.txt", new_name: null, status: "done", error_code: null },
  { id: 11, operation: 1, op: "trash", name: "b.txt", new_name: null, status: "skipped", error_code: "locked_by_process" },
];

const UNDONE: UndoReportView = {
  report: { batch_id: 4, status: "completed", ops_total: 2, done: 2, deleted: 0, skipped: 0, failed: 0, unknown: 0, bytes_done: 0, errors: [] },
  skipped: [],
  changed: 0,
};

type Call = [string, any];

function setup(batches = BATCHES) {
  const calls: Call[] = [];
  mockIPC(
    (cmd, args) => {
      calls.push([cmd, args]);
      if (cmd === "get_locale") return "en-US";
      if (cmd === "history_list") return { batches, next: null };
      if (cmd === "history_entries") return ENTRIES;
      if (cmd === "history_undo") return UNDONE;
      if (cmd === "recovery_resume") return UNDONE.report;
      return null;
    },
    { shouldMockEvents: true },
  );
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  render(
    <QueryClientProvider client={client}>
      <I18nProvider>
        <FeedbackProvider>
          <HistoryScreen />
        </FeedbackProvider>
      </I18nProvider>
    </QueryClientProvider>,
  );
  return calls;
}

const called = (calls: Call[], cmd: string) => calls.filter(([c]) => c === cmd).map(([, args]) => args);

describe("History", () => {
  it("groups batches by day, newest first, with what each did", async () => {
    setup();
    const todayGroup = await screen.findByRole("region", { name: "Today" });
    expect(within(todayGroup).getByText("Moved 2 files to the Trash")).toBeInTheDocument();
    expect(within(todayGroup).getByText("Renamed 2 files")).toBeInTheDocument();
    const january = screen.getByRole("region", { name: /January/ });
    expect(within(january).getByText("Tidied 1 file")).toBeInTheDocument();
    expect(within(january).getByText(/1 left out/)).toBeInTheDocument();
  });

  it("filters by source", async () => {
    const calls = setup();
    await screen.findByRole("region", { name: "Today" });
    fireEvent.click(screen.getByRole("button", { name: "Rename" }));
    await waitFor(() => expect(called(calls, "history_list").at(-1).sources).toEqual(["rename"]));
    expect(screen.getByRole("button", { name: "Rename" })).toHaveAttribute("aria-pressed", "true");
    fireEvent.click(screen.getByRole("button", { name: "All" }));
    await waitFor(() => expect(called(calls, "history_list").at(-1).sources).toEqual([]));
  });

  it("undoes a whole batch and says so in the toast", async () => {
    const calls = setup();
    const row = (await screen.findByText("Moved 2 files to the Trash")).closest("li")!;
    fireEvent.click(within(row).getByRole("button", { name: "Undo" }));
    await waitFor(() => expect(called(calls, "history_undo")).toEqual([{ batchId: 3, operations: null }]));
    const toast = await screen.findByText("Put back 2 files.");
    expect(toast.closest("[aria-live=polite]")).not.toBeNull();
  });

  it("undoes one operation from the details, and shows why others were skipped", async () => {
    const calls = setup();
    const row = (await screen.findByText("Moved 2 files to the Trash")).closest("li")!;
    const details = within(row).getByRole("button", { name: "Details" });
    fireEvent.click(details);
    expect(details).toHaveAttribute("aria-expanded", "true");
    expect(await within(row).findByText("In use by another app")).toBeInTheDocument();
    // Only the done one can be undone.
    fireEvent.click(within(row).getByRole("button", { name: "Undo a.txt" }));
    await waitFor(() => expect(called(calls, "history_undo")).toEqual([{ batchId: 3, operations: [0] }]));
    expect(within(row).queryByRole("button", { name: "Undo b.txt" })).toBeNull();
  });

  it("offers Resume and Roll back for an interrupted batch, not Undo", async () => {
    const calls = setup();
    const row = (await screen.findByText("Renamed 2 files")).closest("li")!;
    expect(within(row).queryByRole("button", { name: "Undo" })).toBeNull();
    fireEvent.click(within(row).getByRole("button", { name: "Resume" }));
    await waitFor(() => expect(called(calls, "recovery_resume")).toEqual([{ batchId: 2 }]));
    expect(within(row).getByRole("button", { name: "Roll back" })).toBeInTheDocument();
  });

  it("shows the empty state when nothing happened yet", async () => {
    setup([]);
    expect(await screen.findByText("Nothing has happened yet")).toBeInTheDocument();
  });
});
