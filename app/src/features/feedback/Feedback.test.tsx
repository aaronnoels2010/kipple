// SPDX-License-Identifier: GPL-3.0-or-later
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import type { ReactNode } from "react";
import { afterEach, beforeEach, describe, expect, it } from "vitest";

import type { BatchReportView, HistoryBatch } from "../../bindings";
import { I18nProvider } from "../../i18n/I18nProvider";
import { RecoveryBanner, SkippedBanner } from "./Banners";
import { FeedbackProvider, useFeedback } from "./FeedbackProvider";

beforeEach(() => localStorage.clear());
afterEach(() => clearMocks());

const PARTIAL: BatchReportView = {
  batch_id: 5,
  status: "partial",
  ops_total: 4,
  done: 1, deleted: 0,
  skipped: 3,
  failed: 0,
  unknown: 0,
  bytes_done: 10,
  errors: [
    { code: "locked_by_process", count: 2 },
    { code: "permission_denied", count: 1 },
  ],
};

const INTERRUPTED: HistoryBatch = {
  id: 9,
  source: "tidy",
  status: "interrupted",
  created_at: 0,
  op_count: 38,
  bytes: 0,
  done: 21,
  failed: 0,
  skipped: 0,
  unknown: 0,
  pending: 17,
  undoes: null,
};

type Call = [string, any];

function setup(answers: Record<string, unknown> = {}) {
  const calls: Call[] = [];
  mockIPC(
    (cmd, args) => {
      calls.push([cmd, args]);
      if (cmd === "get_locale") return "en-US";
      if (cmd in answers) {
        const answer = answers[cmd];
        if (answer instanceof Error) throw { code: answer.message, params: {} };
        return answer;
      }
      return null;
    },
    { shouldMockEvents: true },
  );
  return calls;
}

/** Reports `report` as applied, like a screen does after `plans_apply`. */
function Applier({ report }: { report: BatchReportView }) {
  const { applied } = useFeedback();
  return (
    <button type="button" onClick={() => applied(report, "cleanup")}>
      apply
    </button>
  );
}

function renderWith(children: ReactNode) {
  render(
    <QueryClientProvider client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}>
      <I18nProvider>
        <FeedbackProvider>{children}</FeedbackProvider>
      </I18nProvider>
    </QueryClientProvider>,
  );
}

const called = (calls: Call[], cmd: string) => calls.filter(([c]) => c === cmd).map(([, args]) => args);

describe("feedback after a change", () => {
  it("shows the skipped files by reason, lists them and retries", async () => {
    const calls = setup({
      batches_skipped: [
        { code: "locked_by_process", retryable: true, entries: [{ operation: 1, op: "trash", status: "skipped", name: "report.docx" }] },
      ],
      plans_retry: { id: "retry-1", kind: "retry", expires_at: 0, operations: [], issues: [], skipped: [], bytes: 0 },
      plans_apply: { ...PARTIAL, batch_id: 6, status: "completed", done: 3, skipped: 0, errors: [] },
    });
    renderWith(
      <>
        <Applier report={PARTIAL} />
        <SkippedBanner />
      </>,
    );
    fireEvent.click(await screen.findByRole("button", { name: "apply" }));
    const banner = await screen.findByRole("alert");
    expect(banner).toHaveTextContent("3 files were left out");
    expect(banner).toHaveTextContent("In use by another app: 2 · No permission: 1");
    expect(screen.getByText(/Moved 1 file to the Trash\. 3 were left out\./)).toBeInTheDocument();

    fireEvent.click(screen.getAllByRole("button", { name: "Show files" })[0]!);
    expect(await screen.findByText("report.docx")).toBeInTheDocument();
    expect(called(calls, "batches_skipped")).toEqual([{ batchId: 5 }]);

    fireEvent.click(screen.getByRole("button", { name: "Retry" }));
    await waitFor(() => expect(called(calls, "plans_apply")).toEqual([{ planId: "retry-1", resolutions: [], consent: null }]));
    expect(called(calls, "plans_retry")).toEqual([{ batchId: 5 }]);
    expect(await screen.findByText("Tried again: 3 files done.")).toBeInTheDocument();
    expect(screen.queryByRole("alert")).toBeNull();
  });

  it("undoes the last batch from the toast and with Ctrl+Z", async () => {
    const undone = { report: { ...PARTIAL, batch_id: 8, status: "completed", skipped: 0, errors: [] }, skipped: [{ operation: 0, code: "not_found", name: "gone.txt" }], changed: 0 };
    const calls = setup({ history_undo: undone });
    renderWith(<Applier report={{ ...PARTIAL, skipped: 0, errors: [] }} />);
    fireEvent.click(await screen.findByRole("button", { name: "apply" }));
    fireEvent.keyDown(window, { key: "z", ctrlKey: true, metaKey: true });
    await waitFor(() => expect(called(calls, "history_undo")).toEqual([{ batchId: 5, operations: null }]));
    expect(await screen.findByText(/Put back 1 file\. 1 couldn't be put back\./)).toBeInTheDocument();
    // What Undo left alone, and why.
    fireEvent.click(screen.getByRole("button", { name: "Show files" }));
    expect(await screen.findByText("Moved or deleted since: 1 file")).toBeInTheDocument();
    expect(screen.getByText("gone.txt")).toBeInTheDocument();
  });

  it("says why an Undo was refused", async () => {
    setup({ history_undo: new Error("batch_not_undoable") });
    renderWith(<Applier report={{ ...PARTIAL, skipped: 0, errors: [] }} />);
    fireEvent.click(await screen.findByRole("button", { name: "apply" }));
    fireEvent.click(await screen.findByRole("button", { name: "Undo" }));
    expect(await screen.findByText(/can't be undone/)).toBeInTheDocument();
  });
});

describe("recovery banner", () => {
  it("says what was interrupted and resumes it", async () => {
    const calls = setup({ recovery_list: [INTERRUPTED], recovery_resume: { ...PARTIAL, batch_id: 9, status: "completed", skipped: 0, errors: [] } });
    renderWith(<RecoveryBanner />);
    const banner = await screen.findByRole("region");
    expect(banner).toHaveTextContent("Kipple was interrupted while tidying 38 files");
    expect(banner).toHaveTextContent("21 are done, 17 are not. Nothing was lost.");
    fireEvent.click(screen.getByRole("button", { name: "Resume" }));
    await waitFor(() => expect(called(calls, "recovery_resume")).toEqual([{ batchId: 9 }]));
  });

  it("rolls back, and points to Roll back when a plan is too old to resume", async () => {
    const calls = setup({ recovery_list: [INTERRUPTED], recovery_resume: new Error("plan_expired"), recovery_rollback: { report: PARTIAL, skipped: [], changed: 0 } });
    renderWith(<RecoveryBanner />);
    fireEvent.click(await screen.findByRole("button", { name: "Resume" }));
    expect(await screen.findByText(/too old to resume/)).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Roll back" }));
    await waitFor(() => expect(called(calls, "recovery_rollback")).toEqual([{ batchId: 9 }]));
  });

  it("does not claim nothing was lost when an outcome is unknown, and can be dismissed", async () => {
    setup({ recovery_list: [{ ...INTERRUPTED, unknown: 2, pending: 15 }] });
    renderWith(<RecoveryBanner />);
    const banner = await screen.findByRole("region");
    expect(banner).toHaveTextContent("can't tell what happened to 2 files");
    expect(banner).not.toHaveTextContent("Nothing was lost");
    fireEvent.click(screen.getByRole("button", { name: "Dismiss" }));
    expect(screen.queryByRole("region")).toBeNull();
    expect(JSON.parse(localStorage.getItem("kipple.recovery.dismissed")!)).toEqual([9]);
  });
});
