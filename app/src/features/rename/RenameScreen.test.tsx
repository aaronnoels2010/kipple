// SPDX-License-Identifier: GPL-3.0-or-later
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";

import type { ItemView, PresetView, RenamePreview, RenameRowView, StepView } from "../../bindings";
import { I18nProvider } from "../../i18n/I18nProvider";
import { InlineRename } from "./InlineRename";
import { RenameScreen } from "./RenameScreen";

type Call = [string, any];

const row = (id: number, old_name: string, new_name: string, issues: RenameRowView["issues"] = []): RenameRowView => ({
  item_id: id,
  old_name,
  new_name,
  changed: old_name !== new_name,
  case_only: false,
  issues,
});

const holiday: PresetView = {
  id: "holiday_photos",
  builtin: true,
  name: null,
  steps: [
    { type: "replace", find: "^.*$", with: "Holiday", regex: true, match_case: true, scope: "stem" },
    { type: "date", source: "exif_date", format: "%Y-%m-%d", position: "start", separator: "_" },
    { type: "sequence", start: 1, by: 1, digits: 3, position: "end", separator: "_" },
    { type: "case", style: "lower", scope: "extension" },
  ],
};

function backend({
  preview = (() => ({ rows: [], step_errors: [], apply_count: 0, skip_count: 0 })) as (args: any) => RenamePreview | Promise<RenamePreview>,
  presets = [holiday] as PresetView[],
  plan = (() => ({ id: "plan-1", operations: [{}] })) as (args: any) => unknown,
  apply = (() => ({ done: 2, failed: 0, skipped: 0 })) as (args: any) => unknown,
} = {}) {
  const calls: Call[] = [];
  mockIPC(
    (cmd, args) => {
      calls.push([cmd, args]);
      if (cmd === "get_locale") return "en-US";
      if (cmd === "rename_preview") return preview(args);
      if (cmd === "rename_presets_list") return presets;
      if (cmd === "rename_presets_save") return { id: (args as any).name, builtin: false, name: (args as any).name, steps: (args as any).steps };
      if (cmd === "plans_rename") return plan(args);
      if (cmd === "plans_apply") return apply(args);
      if (cmd === "rename_presets_delete") return null;
      return null;
    },
    { shouldMockEvents: true },
  );
  return calls;
}

const called = (calls: Call[], cmd: string) => calls.filter(([c]) => c === cmd).map(([, a]) => a);
const lastSteps = (calls: Call[]): StepView[] => called(calls, "rename_preview").at(-1)!.steps;

function renderWith(ui: React.ReactNode) {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  return render(
    <I18nProvider>
      <QueryClientProvider client={client}>{ui}</QueryClientProvider>
    </I18nProvider>,
  );
}

const addStep = (label: string) => {
  const select = screen.getByRole("combobox", { name: "Add a step…" });
  fireEvent.change(select, { target: { value: label } });
};

describe("Rename screen", () => {
  afterEach(() => clearMocks());

  it("shows the empty state until Items are sent from Browse", () => {
    backend();
    renderWith(<RenameScreen itemIds={[]} />);
    expect(screen.getByText("Nothing to rename yet")).toBeInTheDocument();
  });

  it("lists before and after, marks the changed part and the rows that can't be renamed, and counts", async () => {
    backend({
      preview: () => ({
        rows: [
          row(1, "IMG_1.jpg", "Holiday_1.jpg"),
          row(2, "IMG_2.jpg", "Holiday_2.jpg"),
          row(3, "a.txt", "a.txt"),
          row(4, "b.txt", "a/b.txt", [{ code: "illegal_char", params: { char: "/" } }]),
        ],
        step_errors: [],
        apply_count: 2,
        skip_count: 1,
      }),
    });
    renderWith(<RenameScreen itemIds={[1, 2, 3, 4]} />);
    const table = await screen.findByRole("table", { name: "New names" });
    const rows = within(table).getAllByRole("row");
    expect(rows).toHaveLength(5);
    expect(within(rows[1]!).getByText("Holiday")).toBeInTheDocument();
    expect(rows[1]!.querySelector("mark")).toHaveTextContent("Holiday");
    expect(rows[3]).toHaveTextContent("Unchanged");
    expect(rows[4]).toHaveAttribute("data-issue", "true");
    expect(rows[4]).toHaveTextContent("The character / isn't allowed in a name.");
    expect(screen.getByText("Rename 2, skip 1")).toBeInTheDocument();
  });

  it("only renders the rows on screen for ten thousand Items", async () => {
    const many = Array.from({ length: 10_000 }, (_, i) => row(i + 1, `f${i}.txt`, `g${i}.txt`));
    backend({ preview: () => ({ rows: many, step_errors: [], apply_count: 10_000, skip_count: 0 }) });
    renderWith(<RenameScreen itemIds={many.map((r) => r.item_id)} />);
    const table = await screen.findByRole("table", { name: "New names" });
    expect(within(table).getAllByRole("row").length).toBeLessThan(80);
    expect(screen.getByText("Rename 10,000, skip 0")).toBeInTheDocument();
  });

  it("sends the steps in order, and reordering changes the order the engine sees", async () => {
    const calls = backend();
    renderWith(<RenameScreen itemIds={[1]} />);
    addStep("prefix");
    addStep("suffix");
    await waitFor(() => expect(lastSteps(calls).map((s) => s.type)).toEqual(["prefix", "suffix"]));
    fireEvent.click(screen.getAllByRole("button", { name: "Move step down" })[0]!);
    await waitFor(() => expect(lastSteps(calls).map((s) => s.type)).toEqual(["suffix", "prefix"]));
    // Dragging the second card onto the first puts it first again.
    const cards = screen.getAllByRole("listitem");
    fireEvent.dragStart(cards[1]!.querySelector("[draggable]")!);
    fireEvent.drop(cards[0]!);
    await waitFor(() => expect(lastSteps(calls).map((s) => s.type)).toEqual(["prefix", "suffix"]));
    expect(called(calls, "rename_preview").at(-1).utcOffsetMinutes).toBe(-new Date().getTimezoneOffset());
  });

  it("shows what the engine says about a step", async () => {
    backend({ preview: () => ({ rows: [], step_errors: [{ index: 0, code: "bad_regex" }], apply_count: 0, skip_count: 0 }) });
    renderWith(<RenameScreen itemIds={[1]} />);
    addStep("replace");
    expect(await screen.findByText("This isn't a valid pattern.")).toBeInTheDocument();
  });

  it("applies through the plan store: plans_rename, then plans_apply with the token", async () => {
    const calls = backend({
      preview: () => ({ rows: [row(1, "a.txt", "b.txt")], step_errors: [], apply_count: 1, skip_count: 0 }),
      apply: () => ({ done: 1, failed: 0, skipped: 0 }),
    });
    renderWith(<RenameScreen itemIds={[1]} />);
    addStep("prefix");
    const button = await screen.findByRole("button", { name: "Rename" });
    await waitFor(() => expect(button).not.toHaveAttribute("aria-disabled", "true"));
    fireEvent.click(button);
    expect(await screen.findByText("Renamed 1 file.")).toBeInTheDocument();
    expect(called(calls, "plans_rename")[0].itemIds).toEqual([1]);
    expect(called(calls, "plans_apply")[0]).toMatchObject({ planId: "plan-1", resolutions: [], consent: null });
  });

  it("after applying, waits for a fresh preview before it can apply again", async () => {
    let renamed = false;
    let release: (() => void) | undefined;
    const calls = backend({
      preview: () =>
        renamed
          ? new Promise<RenamePreview>((resolve) => {
              release = () => resolve({ rows: [row(1, "x_a.txt", "x_x_a.txt")], step_errors: [], apply_count: 1, skip_count: 0 });
            })
          : { rows: [row(1, "a.txt", "x_a.txt")], step_errors: [], apply_count: 1, skip_count: 0 },
      apply: () => {
        renamed = true;
        return { done: 1, failed: 0, skipped: 0 };
      },
    });
    renderWith(<RenameScreen itemIds={[1]} />);
    addStep("prefix");
    const button = await screen.findByRole("button", { name: "Rename" });
    await waitFor(() => expect(button).not.toHaveAttribute("aria-disabled", "true"));
    fireEvent.click(button);
    expect(await screen.findByText("Renamed 1 file.")).toBeInTheDocument();
    // The table still shows the old names: they can't be applied a second time.
    await waitFor(() => expect(release).toBeDefined());
    expect(button).toHaveAttribute("aria-disabled", "true");
    fireEvent.click(button);
    release!();
    expect(await screen.findByTitle("x_x_a.txt")).toBeInTheDocument();
    await waitFor(() => expect(button).not.toHaveAttribute("aria-disabled", "true"));
    expect(called(calls, "plans_rename")).toHaveLength(1);
  });

  it("refuses a plan that doesn't match the preview, and throws it away", async () => {
    const calls = backend({
      preview: () => ({ rows: [row(1, "a.txt", "x_a.txt")], step_errors: [], apply_count: 1, skip_count: 0 }),
      plan: () => ({ id: "plan-1", operations: [{}, {}] }),
    });
    renderWith(<RenameScreen itemIds={[1]} />);
    addStep("prefix");
    const button = await screen.findByRole("button", { name: "Rename" });
    await waitFor(() => expect(button).not.toHaveAttribute("aria-disabled", "true"));
    fireEvent.click(button);
    expect(await screen.findByRole("alert")).toHaveTextContent("The files changed since the preview.");
    await waitFor(() => expect(called(calls, "plans_discard")).toEqual([{ planId: "plan-1" }]));
    expect(called(calls, "plans_apply")).toHaveLength(0);
  });

  it("shows the plan store's words for a plan error", async () => {
    backend({
      preview: () => ({ rows: [row(1, "a.txt", "x_a.txt")], step_errors: [], apply_count: 1, skip_count: 0 }),
      plan: () => {
        throw { code: "plan_policy_exceeded", params: {} };
      },
    });
    renderWith(<RenameScreen itemIds={[1]} />);
    addStep("prefix");
    const button = await screen.findByRole("button", { name: "Rename" });
    await waitFor(() => expect(button).not.toHaveAttribute("aria-disabled", "true"));
    fireEvent.click(button);
    expect(await screen.findByRole("alert")).toHaveTextContent("This change is bigger than Kipple allows in one go.");
  });

  it("asks before applying a plan the policy wants confirmed", async () => {
    let first = true;
    const calls = backend({
      preview: () => ({ rows: [row(1, "a.txt", "b.txt")], step_errors: [], apply_count: 1, skip_count: 0 }),
      apply: () => {
        if (first) {
          first = false;
          throw { code: "plan_needs_confirmation", params: { ops: 500, bytes: 10 } };
        }
        return { done: 1, failed: 0, skipped: 0 };
      },
    });
    renderWith(<RenameScreen itemIds={[1]} />);
    addStep("prefix");
    const button = await screen.findByRole("button", { name: "Rename" });
    await waitFor(() => expect(button).not.toHaveAttribute("aria-disabled", "true"));
    fireEvent.click(button);
    const dialog = await screen.findByRole("dialog");
    expect(dialog).toHaveTextContent("500 files");
    fireEvent.click(within(dialog).getByRole("button", { name: "Rename" }));
    await waitFor(() => expect(called(calls, "plans_apply")).toHaveLength(2));
    expect(called(calls, "plans_apply")[1].consent).toEqual({ confirmed: true, delete_permanently: null });
  });

  it("loads a preset into the pipeline", async () => {
    const calls = backend();
    renderWith(<RenameScreen itemIds={[1]} />);
    const select = await screen.findByRole("combobox", { name: "Preset" });
    await screen.findByRole("option", { name: "Holiday photos" });
    fireEvent.change(select, { target: { value: "holiday_photos" } });
    await waitFor(() => expect(lastSteps(calls)).toEqual(holiday.steps));
    expect(screen.getAllByRole("listitem")).toHaveLength(4);
  });

  it("asks before deleting one of your presets", async () => {
    const mine: PresetView = { id: "Mine", builtin: false, name: "Mine", steps: [{ type: "trim" }] };
    const calls = backend({ presets: [holiday, mine] });
    renderWith(<RenameScreen itemIds={[1]} />);
    const select = await screen.findByRole("combobox", { name: "Preset" });
    await screen.findByRole("option", { name: "Mine" });
    fireEvent.change(select, { target: { value: "Mine" } });
    fireEvent.click(screen.getByRole("button", { name: "Delete preset" }));
    const dialog = await screen.findByRole("dialog");
    fireEvent.click(within(dialog).getByRole("button", { name: "Cancel" }));
    expect(called(calls, "rename_presets_delete")).toHaveLength(0);
    fireEvent.click(screen.getByRole("button", { name: "Delete preset" }));
    fireEvent.click(within(await screen.findByRole("dialog")).getByRole("button", { name: "Delete" }));
    await waitFor(() => expect(called(calls, "rename_presets_delete")).toEqual([{ id: "Mine" }]));
  });

  it("saves the pipeline as a preset under a name", async () => {
    const calls = backend();
    renderWith(<RenameScreen itemIds={[1]} />);
    addStep("trim");
    fireEvent.change(screen.getByRole("textbox", { name: "Save as" }), { target: { value: "Mine" } });
    fireEvent.click(screen.getByRole("button", { name: "Save preset" }));
    await waitFor(() => expect(called(calls, "rename_presets_save")).toHaveLength(1));
    expect(called(calls, "rename_presets_save")[0]).toEqual({ name: "Mine", steps: [{ type: "trim" }] });
  });
});

const photo = (extra: Partial<ItemView> = {}): ItemView => ({
  id: 7,
  location_id: 1,
  path: "/x/photo.jpg",
  name: "photo.jpg",
  kind: "file",
  size: 1,
  created: null,
  modified: 0,
  last_used: null,
  category: "images",
  is_hidden: false,
  is_placeholder: false,
  is_screenshot: false,
  offline: false,
  ...extra,
});

describe("Inline rename", () => {
  afterEach(() => clearMocks());

  it("edits only the name before the extension and checks it live", async () => {
    const calls = backend({
      preview: (args) => {
        const text = args.steps[0].text as string;
        const bad = text.includes(":");
        return {
          rows: [row(7, "photo.jpg", `${text}.jpg`, bad ? [{ code: "illegal_char", params: { char: ":" } }] : [])],
          step_errors: [],
          apply_count: bad ? 0 : 1,
          skip_count: bad ? 1 : 0,
        };
      },
    });
    let closed = false;
    renderWith(<InlineRename item={photo()} onClose={() => (closed = true)} />);
    const input = screen.getByRole("textbox", { name: "New name" });
    expect(input).toHaveValue("photo");
    expect(screen.getByText(".jpg")).toBeInTheDocument();
    const save = screen.getByRole("button", { name: "Rename" });
    expect(save).toBeDisabled();

    fireEvent.change(input, { target: { value: "a:b" } });
    expect(await screen.findByText("The character : isn't allowed in a name.")).toBeInTheDocument();
    expect(save).toBeDisabled();

    fireEvent.change(input, { target: { value: "holiday" } });
    await waitFor(() => expect(save).toBeEnabled());
    fireEvent.click(save);
    await waitFor(() => expect(closed).toBe(true));
    expect(called(calls, "plans_rename")[0]).toMatchObject({
      itemIds: [7],
      steps: [{ type: "set", text: "holiday", scope: "stem" }],
    });
    expect(called(calls, "plans_apply")).toHaveLength(1);
  });

  it("stays open and says so when the rename fails", async () => {
    backend({
      preview: (args) => ({ rows: [row(7, "photo.jpg", `${args.steps[0].text}.jpg`)], step_errors: [], apply_count: 1, skip_count: 0 }),
      apply: () => ({ done: 0, failed: 1, skipped: 0 }),
    });
    let closed = false;
    renderWith(<InlineRename item={photo()} onClose={() => (closed = true)} />);
    fireEvent.change(screen.getByRole("textbox", { name: "New name" }), { target: { value: "holiday" } });
    const save = screen.getByRole("button", { name: "Rename" });
    await waitFor(() => expect(save).toBeEnabled());
    fireEvent.click(save);
    expect(await screen.findByRole("alert")).toHaveTextContent("Renamed 0 files, 1 failed.");
    expect(closed).toBe(false);
  });

  it("doesn't submit a name the engine hasn't checked yet", async () => {
    const calls = backend({
      preview: (args) => {
        const text = args.steps[0].text as string;
        // The check of `a/b` never comes back in time.
        if (text.includes("/")) return new Promise<RenamePreview>(() => {});
        return { rows: [row(7, "photo.jpg", `${text}.jpg`)], step_errors: [], apply_count: 1, skip_count: 0 };
      },
    });
    renderWith(<InlineRename item={photo()} onClose={() => {}} />);
    const input = screen.getByRole("textbox", { name: "New name" });
    fireEvent.change(input, { target: { value: "holiday" } });
    const save = screen.getByRole("button", { name: "Rename" });
    await waitFor(() => expect(save).toBeEnabled());
    fireEvent.change(input, { target: { value: "a/b" } });
    expect(save).toBeDisabled();
    fireEvent.submit(input.closest("form")!);
    await new Promise((r) => setTimeout(r, 100));
    expect(called(calls, "plans_rename")).toHaveLength(0);
  });

  it("closes on Escape without changing anything", () => {
    const calls = backend();
    let closed = false;
    renderWith(<InlineRename item={photo()} onClose={() => (closed = true)} />);
    fireEvent.keyDown(screen.getByRole("textbox", { name: "New name" }), { key: "Escape" });
    expect(closed).toBe(true);
    expect(called(calls, "plans_rename")).toHaveLength(0);
  });

  it("keeps a folder's whole name editable", () => {
    backend();
    renderWith(<InlineRename item={photo({ kind: "dir", name: "v1.2" })} onClose={() => {}} />);
    expect(screen.getByRole("textbox", { name: "New name" })).toHaveValue("v1.2");
  });
});
