// SPDX-License-Identifier: GPL-3.0-or-later
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { emit } from "@tauri-apps/api/event";
import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { useEffect } from "react";
import { afterEach, describe, expect, it } from "vitest";

import type { BatchReportView, ItemView, LocationView, PlanView } from "../../bindings";
import { I18nProvider } from "../../i18n/I18nProvider";
import { Sidebar } from "../../shell/Sidebar";
import { BrowseProvider, useBrowseState } from "../browse/BrowseProvider";
import { BrowseScreen } from "../browse/BrowseScreen";
import { FeedbackProvider } from "../feedback/FeedbackProvider";
import { DRAG_TYPE } from "./drag";
import { MoveProvider } from "./MoveProvider";

const downloads: LocationView = {
  id: 1,
  kind: "downloads",
  path: "/Users/zoe/Downloads",
  enabled: true,
  online: true,
  in_sync_root: false,
  can_trash: true,
};
const desktop: LocationView = { ...downloads, id: 2, kind: "desktop", path: "/Users/zoe/Desktop" };

function item(id: number, name: string, extra: Partial<ItemView> = {}): ItemView {
  return {
    id,
    location_id: 1,
    path: `/Users/zoe/Downloads/${name}`,
    name,
    kind: "file",
    size: 1000,
    created: null,
    modified: null,
    last_used: null,
    category: "documents",
    is_hidden: false,
    is_placeholder: false,
    is_screenshot: false,
    offline: false,
    ...extra,
  };
}

const invoice = item(1, "invoice.pdf");
const photos = item(2, "Photos", { kind: "dir", category: "folders" });

function plan(extra: Partial<PlanView> = {}): PlanView {
  return {
    id: "plan-1",
    kind: "move",
    expires_at: null,
    operations: [{ index: 0, op: "move", name: "invoice.pdf", size: 1000, new_name: "invoice.pdf" }],
    issues: [],
    skipped: [],
    bytes: 1000,
    ...extra,
  };
}

const report: BatchReportView = {
  batch_id: 4,
  status: "completed",
  ops_total: 1,
  done: 1, deleted: 0,
  skipped: 0,
  failed: 0,
  unknown: 0,
  bytes_done: 1000,
  errors: [],
};

type Call = [string, any];

function backend(answers: { move?: () => unknown; pick?: () => unknown; apply?: () => unknown } = {}) {
  const calls: Call[] = [];
  mockIPC(
    (cmd, args) => {
      calls.push([cmd, args]);
      if (cmd === "get_locale") return "en-US";
      if (cmd === "preview_open" || cmd === "items_get") throw { code: "preview_unsupported", params: {} };
      if (cmd === "locations_list") return [downloads, desktop];
      if (cmd === "scan_status") return [];
      if (cmd === "items_query") return { items: [invoice, photos], next: null };
      if (cmd === "plans_move") return answers.move ? answers.move() : plan();
      if (cmd === "destinations_pick") return answers.pick ? answers.pick() : { token: "tok", name: "Archive" };
      if (cmd === "plans_apply") return answers.apply ? answers.apply() : report;
      if (cmd === "history_undo") return { report: { ...report, batch_id: 5 }, skipped: [], changed: 0 };
      return null;
    },
    { shouldMockEvents: true },
  );
  return calls;
}

const called = (calls: Call[], cmd: string) => calls.filter(([c]) => c === cmd).map(([, a]) => a);

function renderBrowse(location?: number) {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  function Seed() {
    const { update } = useBrowseState();
    useEffect(() => update({ location }), [update]);
    return null;
  }
  return render(
    <I18nProvider>
      <QueryClientProvider client={client}>
        <BrowseProvider>
          <FeedbackProvider>
            <MoveProvider>
              {location !== undefined && <Seed />}
              <Sidebar current="browse" onSelect={() => {}} />
              <BrowseScreen />
            </MoveProvider>
          </FeedbackProvider>
        </BrowseProvider>
      </QueryClientProvider>
    </I18nProvider>,
  );
}

const list = () => screen.findByRole("listbox", { name: "Files" });
const row = (name: string) => within(screen.getByRole("listbox", { name: "Files" })).getByRole("option", { name: new RegExp(name) });

/** A drag's data, as the webview keeps it between dragstart and drop. */
class FakeDataTransfer {
  data = new Map<string, string>();
  effectAllowed = "";
  dropEffect = "";
  get types() {
    return [...this.data.keys()];
  }
  setData(type: string, value: string) {
    this.data.set(type, value);
  }
  getData(type: string) {
    return this.data.get(type) ?? "";
  }
}

describe("Moving files from Browse", () => {
  afterEach(() => clearMocks());

  it("cut and paste into a folder shows the dry run, and confirming applies it with progress", async () => {
    const calls = backend({
      apply: () => {
        void emit("batch-progress", { batch_id: 4, ops_done: 1, ops_total: 1, bytes_done: 0, bytes_total: 0, finished: true });
        return report;
      },
    });
    renderBrowse();
    const box = await list();
    fireEvent.click(row("invoice.pdf"));
    fireEvent.keyDown(box, { key: "x", ctrlKey: true });
    expect(await screen.findByText(/1 file cut/)).toBeInTheDocument();
    expect(called(calls, "plans_move")).toEqual([]);

    fireEvent.click(row("Photos"));
    fireEvent.keyDown(box, { key: "v", ctrlKey: true });
    const dialog = await screen.findByRole("dialog", { name: "Move 1 file to “Photos”" });
    expect(called(calls, "plans_move")).toEqual([{ itemIds: [1], destination: { kind: "item", id: 2 } }]);
    expect(within(dialog).getByText(/1 file, 1 KB/)).toBeInTheDocument();
    expect(within(dialog).getByRole("list", { name: "Files in this change" })).toHaveTextContent("invoice.pdf");
    // Nothing ran yet.
    expect(called(calls, "plans_apply")).toEqual([]);

    fireEvent.click(within(dialog).getByRole("button", { name: "Move 1 file" }));
    // The result is the toast with Undo (K-4.10), not a line in Browse.
    expect(await screen.findByText("Moved 1 file to “Photos”.")).toBeInTheDocument();
    expect(called(calls, "plans_apply")).toEqual([{ planId: "plan-1", resolutions: [], consent: null }]);
    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
    fireEvent.click(screen.getByRole("button", { name: "Undo" }));
    await waitFor(() => expect(called(calls, "history_undo")).toEqual([{ batchId: 4, operations: null }]));
    expect(await screen.findByText("Put back 1 file.")).toBeInTheDocument();
  });

  it("paste asks for a folder when none is selected and Browse shows no single Location", async () => {
    const calls = backend();
    renderBrowse();
    const box = await list();
    fireEvent.click(row("invoice.pdf"));
    fireEvent.keyDown(box, { key: "x", ctrlKey: true });
    fireEvent.keyDown(box, { key: "v", ctrlKey: true });
    expect(await screen.findByRole("alert")).toHaveTextContent("Select a folder, or a location in the sidebar");
    expect(called(calls, "plans_move")).toEqual([]);
  });

  it("paste with a file selected goes into the Location Browse shows", async () => {
    const calls = backend();
    renderBrowse(2);
    const box = await list();
    await waitFor(() => expect(screen.getByRole("button", { name: /Desktop/, pressed: true })).toBeInTheDocument());
    fireEvent.click(row("invoice.pdf"));
    fireEvent.keyDown(box, { key: "x", ctrlKey: true });
    fireEvent.keyDown(box, { key: "v", ctrlKey: true });
    await screen.findByRole("dialog", { name: "Move 1 file to “Desktop”" });
    expect(called(calls, "plans_move")).toEqual([{ itemIds: [1], destination: { kind: "location", id: 2 } }]);
  });

  it("dragging a file onto a folder row or a sidebar Location moves it there", async () => {
    const calls = backend();
    renderBrowse();
    await list();
    const data = new FakeDataTransfer();
    fireEvent.dragStart(row("invoice.pdf"), { dataTransfer: data });
    expect(data.getData(DRAG_TYPE)).toBe("[1]");
    // A folder row takes the drag; a file row doesn't.
    expect(fireEvent.dragOver(row("Photos"), { dataTransfer: data })).toBe(false);
    expect(fireEvent.dragOver(row("invoice.pdf"), { dataTransfer: data })).toBe(true);
    fireEvent.drop(row("Photos"), { dataTransfer: data });
    const dialog = await screen.findByRole("dialog", { name: "Move 1 file to “Photos”" });
    fireEvent.click(within(dialog).getByRole("button", { name: "Cancel" }));
    await waitFor(() => expect(called(calls, "plans_discard")).toEqual([{ planId: "plan-1" }]));

    fireEvent.drop(screen.getByRole("button", { name: /Desktop/ }), { dataTransfer: data });
    await screen.findByRole("dialog", { name: "Move 1 file to “Desktop”" });
    expect(called(calls, "plans_move").at(-1)).toEqual({ itemIds: [1], destination: { kind: "location", id: 2 } });
  });

  it("a drop from outside the app (no Items in it) does nothing", async () => {
    const calls = backend();
    renderBrowse();
    await list();
    const files = new FakeDataTransfer();
    files.setData("Files", "");
    expect(fireEvent.dragOver(row("Photos"), { dataTransfer: files })).toBe(true);
    fireEvent.drop(row("Photos"), { dataTransfer: files });
    await act(async () => {});
    expect(called(calls, "plans_move")).toEqual([]);
  });

  it("Move to… asks for a folder in the OS dialog and moves by its token; cancelling the dialog does nothing", async () => {
    let picked: unknown = null;
    const calls = backend({ pick: () => picked });
    renderBrowse();
    await list();
    fireEvent.click(row("invoice.pdf"));
    fireEvent.click(screen.getByRole("button", { name: "Move to…" }));
    await waitFor(() => expect(called(calls, "destinations_pick")).toHaveLength(1));
    expect(called(calls, "plans_move")).toEqual([]);
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();

    picked = { token: "tok", name: "Archive" };
    fireEvent.click(screen.getByRole("button", { name: "Move to…" }));
    await screen.findByRole("dialog", { name: "Move 1 file to “Archive”" });
    expect(called(calls, "plans_move")).toEqual([{ itemIds: [1], destination: { kind: "token", token: "tok" } }]);
  });

  it("a move to another drive is refused with its own message", async () => {
    backend({
      move: () => {
        throw { code: "move_cross_volume", params: {} };
      },
    });
    renderBrowse();
    await list();
    fireEvent.click(row("invoice.pdf"));
    fireEvent.click(screen.getByRole("button", { name: "Move to…" }));
    const dialog = await screen.findByRole("dialog");
    expect(await within(dialog).findByRole("alert")).toHaveTextContent("Kipple moves files within one drive only");
    expect(within(dialog).queryByRole("button", { name: /Move \d/ })).not.toBeInTheDocument();
  });

  it("conflicts get one choice for all, sent as the resolution; left-out files are listed by name", async () => {
    const calls = backend({
      move: () =>
        plan({
          issues: [{ operation: 0, code: "conflict", severity: "blocking", params: { with: "existing" } }],
          skipped: [{ item_id: 2, code: "move_into_itself" }],
        }),
    });
    renderBrowse();
    await list();
    const data = new FakeDataTransfer();
    fireEvent.dragStart(row("invoice.pdf"), { dataTransfer: data });
    fireEvent.drop(row("Photos"), { dataTransfer: data });
    const dialog = await screen.findByRole("dialog");
    const choice = within(dialog).getByRole("group", { name: /1 file has the same name/ });
    expect(within(choice).getByRole("radio", { name: /Keep both/ })).toBeChecked();
    fireEvent.click(within(choice).getByRole("radio", { name: /Skip these files/ }));
    // Skipping the only file leaves nothing to do.
    expect(within(dialog).getByRole("button", { name: "Move 0 files" })).toBeDisabled();
    fireEvent.click(within(choice).getByRole("radio", { name: /Replace/ }));
    expect(within(dialog).getByText(/A folder can't move into itself/)).toBeInTheDocument();
    fireEvent.click(within(dialog).getByRole("button", { name: "Move 1 file" }));
    await waitFor(() =>
      expect(called(calls, "plans_apply")).toEqual([
        { planId: "plan-1", resolutions: [{ operation: null, resolution: "replace" }], consent: null },
      ]),
    );
  });

  it("a big move asks for confirmation and confirming sends the consent", async () => {
    let first = true;
    const calls = backend({
      apply: () => {
        if (first) {
          first = false;
          throw { code: "plan_needs_confirmation", params: { ops: 1, bytes: 1000 } };
        }
        return report;
      },
    });
    renderBrowse();
    const box = await list();
    fireEvent.click(row("invoice.pdf"));
    fireEvent.keyDown(box, { key: "x", ctrlKey: true });
    fireEvent.click(row("Photos"));
    fireEvent.keyDown(box, { key: "v", ctrlKey: true });
    const dialog = await screen.findByRole("dialog");
    fireEvent.click(within(dialog).getByRole("button", { name: "Move 1 file" }));
    fireEvent.click(await within(dialog).findByRole("button", { name: "Confirm 1 file" }));
    await screen.findByText("Moved 1 file to “Photos”.");
    expect(called(calls, "plans_apply").at(-1)).toEqual({
      planId: "plan-1",
      resolutions: [],
      consent: { confirmed: true, delete_permanently: null, instead_of_trash: false },
    });
  });
});
