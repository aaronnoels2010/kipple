// SPDX-License-Identifier: GPL-3.0-or-later
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

import type { BatchReportView, PlanView } from "../../bindings";
import { I18nProvider } from "../../i18n/I18nProvider";
import { FeedbackProvider } from "../feedback/FeedbackProvider";
import { TrashDialog } from "./TrashDialog";

afterEach(() => clearMocks());

const op = (index: number, name: string, size = 1000) => ({ index, op: "trash", name, size, new_name: null });

const PLAN: PlanView = {
  id: "plan-1",
  kind: "cleanup",
  expires_at: 0,
  operations: [op(0, "a.dmg"), op(1, "b.dmg")],
  issues: [],
  skipped: [],
  bytes: 2000,
};

const NO_TRASH: PlanView = {
  ...PLAN,
  operations: [op(0, "a.dmg"), op(1, "nas1.jpg"), op(2, "nas2.jpg")],
  issues: [1, 2].map((operation) => ({ operation, code: "no_trash_on_volume", severity: "blocking", params: {} })),
};

const REPORT: BatchReportView = { batch_id: 7, status: "completed", ops_total: 2, done: 2, deleted: 0, skipped: 0, failed: 0, unknown: 0, bytes_done: 2000, errors: [] };

type Call = [string, any];

function setup(plan: PlanView = PLAN, apply: (args: any) => unknown = () => REPORT, itemIds = [1, 2]) {
  const calls: Call[] = [];
  mockIPC(
    (cmd, args) => {
      calls.push([cmd, args]);
      if (cmd === "get_locale") return "en-US";
      if (cmd === "plans_trash") return plan;
      if (cmd === "plans_apply") return apply(args);
      return null;
    },
    { shouldMockEvents: true },
  );
  const onClose = vi.fn();
  render(
    <QueryClientProvider client={new QueryClient()}>
      <I18nProvider>
        <FeedbackProvider>
          <TrashDialog itemIds={itemIds} onClose={onClose} />
        </FeedbackProvider>
      </I18nProvider>
    </QueryClientProvider>,
  );
  return { calls, onClose };
}

const called = (calls: Call[], cmd: string) => calls.filter(([c]) => c === cmd).map(([, args]) => args);

describe("Move to Trash", () => {
  it("shows the dry run, applies it and offers Undo in the toast", async () => {
    const { calls, onClose } = setup();
    expect(await screen.findByRole("heading", { name: "Move 2 files to the Trash?" })).toBeInTheDocument();
    expect(called(calls, "plans_trash")).toEqual([{ itemIds: [1, 2] }]);
    // The title shows while the plan is made: wait for the dry run itself.
    expect(await screen.findByText(/2 files, 2 KB/)).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Move 2 files to the Trash" }));
    await waitFor(() => expect(onClose).toHaveBeenCalled());
    expect(called(calls, "plans_apply")).toEqual([{ planId: "plan-1", resolutions: [], consent: null }]);
    expect(await screen.findByText("Moved 2 files to the Trash.")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Undo" })).toBeInTheDocument();
  });

  it("discards the plan when cancelled", async () => {
    const { calls, onClose } = setup();
    fireEvent.click(await screen.findByRole("button", { name: "Cancel" }));
    expect(onClose).toHaveBeenCalled();
    await waitFor(() => expect(called(calls, "plans_discard")).toEqual([{ planId: "plan-1" }]));
    expect(called(calls, "plans_apply")).toEqual([]);
  });

  it("asks for a yes on a big plan and sends it", async () => {
    let first = true;
    const { calls } = setup(PLAN, () => {
      if (first) {
        first = false;
        throw { code: "plan_needs_confirmation", params: { ops: 2000, bytes: 1 } };
      }
      return REPORT;
    });
    fireEvent.click(await screen.findByRole("button", { name: "Move 2 files to the Trash" }));
    expect(await screen.findByText(/This is a big change/)).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Confirm 2 files" }));
    await waitFor(() => expect(called(calls, "plans_apply")).toHaveLength(2));
    expect(called(calls, "plans_apply")[1].consent).toEqual({ confirmed: true, delete_permanently: null, instead_of_trash: false });
  });

  it("needs the typed `delete N` before deleting files on a drive without a Trash", async () => {
    const { calls } = setup(NO_TRASH, () => REPORT, [1, 2, 3]);
    expect(await screen.findByRole("heading", { name: "Move 3 files to the Trash?" })).toBeInTheDocument();
    expect(await screen.findByText(/2 files are on a drive without a Trash/)).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Move 1 file to the Trash" }));

    const dialog = await screen.findByRole("alertdialog");
    expect(dialog).toHaveTextContent("This drive has no Trash");
    const keep = screen.getByRole("button", { name: "Keep files" });
    await waitFor(() => expect(keep).toHaveFocus());
    const remove = screen.getByRole("button", { name: "Delete 2 files permanently" });
    const field = screen.getByLabelText("Type delete 2 to confirm");
    expect(remove).toBeDisabled();
    fireEvent.change(field, { target: { value: "delete 3" } });
    expect(remove).toBeDisabled();
    fireEvent.change(field, { target: { value: "  Delete   2 " } });
    expect(remove).toBeEnabled();
    fireEvent.click(remove);
    await waitFor(() => expect(called(calls, "plans_apply")).toHaveLength(1));
    expect(called(calls, "plans_apply")[0].consent).toEqual({ confirmed: false, delete_permanently: 2, instead_of_trash: false });
  });

  it("deletes everything for good when the user chooses that and types it, without Undo", async () => {
    const { calls } = setup(PLAN, () => ({ ...REPORT, deleted: 2 }));
    fireEvent.click(await screen.findByRole("button", { name: "Delete permanently…" }));
    expect(await screen.findByRole("alertdialog", { name: "Delete these 2 items permanently?" })).toHaveTextContent("2 KB");
    // Back to the dry run: nothing happened, and the Trash is still the default.
    fireEvent.click(screen.getByRole("button", { name: "Go back" }));
    expect(await screen.findByRole("button", { name: "Move 2 files to the Trash" })).toBeInTheDocument();
    expect(called(calls, "plans_apply")).toEqual([]);
    fireEvent.click(screen.getByRole("button", { name: "Delete permanently…" }));
    fireEvent.change(await screen.findByLabelText("Type delete 2 to confirm"), { target: { value: "delete 2" } });
    fireEvent.click(screen.getByRole("button", { name: "Delete 2 files permanently" }));
    expect(await screen.findByText("Deleted 2 items permanently.")).toBeInTheDocument();
    expect(called(calls, "plans_apply")[0].consent).toEqual({ confirmed: false, delete_permanently: 2, instead_of_trash: true });
    expect(screen.queryByRole("button", { name: "Undo" })).toBeNull();
  });

  const deleteTwo = async () => {
    fireEvent.click(await screen.findByRole("button", { name: "Delete permanently…" }));
    fireEvent.change(await screen.findByLabelText("Type delete 2 to confirm"), { target: { value: "delete 2" } });
    fireEvent.click(screen.getByRole("button", { name: "Delete 2 files permanently" }));
  };

  it("says what really happened: the Trash after all, with Undo", async () => {
    setup(PLAN, () => ({ ...REPORT, deleted: 0 }));
    await deleteTwo();
    expect(await screen.findByText("Moved 2 files to the Trash.")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Undo" })).toBeInTheDocument();
  });

  it("a second yes for a big plan still says that it is permanent", async () => {
    let first = true;
    const { calls } = setup(PLAN, () => {
      if (!first) return { ...REPORT, deleted: 2 };
      first = false;
      throw { code: "plan_needs_confirmation", params: { ops: 2000, bytes: 1 } };
    });
    await deleteTwo();
    expect(await screen.findByRole("alert")).toHaveTextContent("2 files will be deleted permanently, not moved to the Trash.");
    fireEvent.click(screen.getByRole("button", { name: "Delete 2 files permanently" }));
    await waitFor(() => expect(called(calls, "plans_apply")).toHaveLength(2));
    expect(called(calls, "plans_apply")[1].consent).toEqual({ confirmed: true, delete_permanently: 2, instead_of_trash: true });
  });

  it("names no size when a folder is in the plan", async () => {
    setup({ ...PLAN, operations: [op(0, "folder", 0), op(1, "b.dmg")] });
    fireEvent.click(await screen.findByRole("button", { name: "Delete permanently…" }));
    expect(await screen.findByRole("alertdialog")).toHaveTextContent("This skips the Trash. A folder goes with everything in it.");
  });

  it("keeps the files on a drive without a Trash and still trashes the others", async () => {
    const { calls } = setup(NO_TRASH, () => REPORT, [1, 2, 3]);
    fireEvent.click(await screen.findByRole("button", { name: "Move 1 file to the Trash" }));
    fireEvent.click(await screen.findByRole("button", { name: "Keep files" }));
    await waitFor(() => expect(called(calls, "plans_apply")).toHaveLength(1));
    expect(called(calls, "plans_apply")[0].consent).toBeNull();
  });

  it("with only files on a drive without a Trash, Continue asks and Keep files closes without a change", async () => {
    const plan: PlanView = { ...NO_TRASH, operations: NO_TRASH.operations.slice(1) };
    const { calls, onClose } = setup(plan, () => REPORT, [2, 3]);
    fireEvent.click(await screen.findByRole("button", { name: "Continue" }));
    fireEvent.click(await screen.findByRole("button", { name: "Keep files" }));
    await waitFor(() => expect(onClose).toHaveBeenCalled());
    await waitFor(() => expect(called(calls, "plans_discard")).toEqual([{ planId: "plan-1" }]));
    expect(called(calls, "plans_apply")).toEqual([]);
  });

  it("says why the plan couldn't be made", async () => {
    mockIPC((cmd) => {
      if (cmd === "get_locale") return "en-US";
      if (cmd === "plans_trash") throw { code: "plan_empty", params: {} };
      return null;
    });
    render(
      <QueryClientProvider client={new QueryClient()}>
        <I18nProvider>
          <TrashDialog itemIds={[1]} onClose={() => {}} />
        </I18nProvider>
      </QueryClientProvider>,
    );
    expect(await screen.findByRole("alert")).toHaveTextContent("There is nothing to do for these files.");
  });
});
