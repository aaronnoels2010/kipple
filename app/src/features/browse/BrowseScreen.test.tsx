// SPDX-License-Identifier: GPL-3.0-or-later
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { emit } from "@tauri-apps/api/event";
import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";

import type { ItemView, ItemsPage, LocationView, ScanView } from "../../bindings";
import { I18nProvider } from "../../i18n/I18nProvider";
import { Sidebar } from "../../shell/Sidebar";
import { BrowseProvider, useBrowseState } from "./BrowseProvider";
import { BrowseScreen } from "./BrowseScreen";

const downloads: LocationView = {
  id: 1,
  kind: "downloads",
  path: "/Users/zoe/Downloads",
  enabled: true,
  online: true,
  in_sync_root: false,
  can_trash: true,
};
const usb: LocationView = { ...downloads, id: 2, kind: "custom", path: "/Volumes/USB/Photos", online: false };

function item(id: number, name: string, extra: Partial<ItemView> = {}): ItemView {
  return {
    id,
    location_id: 1,
    path: `/Users/zoe/Downloads/${name}`,
    name,
    kind: "file",
    size: 2_500_000,
    created: null,
    modified: Date.UTC(2026, 0, 15),
    last_used: null,
    category: "documents",
    is_hidden: false,
    is_placeholder: false,
    is_screenshot: false,
    offline: false,
    ...extra,
  };
}

const baseDetail = {
  ext: "pdf",
  mime: "application/pdf",
  last_used_source: "spotlight",
  origin_url: "https://example.org/files/invoice.pdf",
  width: null,
  height: null,
  taken_at: null,
  camera_make: null,
  camera_model: null,
  pages: null,
  duration_seconds: null,
};

type Call = [string, any];

/** A fake backend that records every call. `pages` answers items_query one page after the other. */
function backend({
  locations = [downloads],
  scans = [] as ScanView[],
  pages = [{ items: [], next: null }] as ItemsPage[],
  search = { items: [], next: null } as ItemsPage,
  open = (() => ({ opened: true, confirm: null })) as (args: any) => unknown,
  detail = ((args: any) => ({ ...baseDetail, item: item(args.id, "invoice.pdf") })) as (args: any) => unknown,
  preview = (() => ({ url: "kipple-preview://localhost/abc", kind: "image", mime: "image/png", size: 10 })) as (
    args: any,
  ) => unknown,
} = {}) {
  const calls: Call[] = [];
  mockIPC(
    (cmd, args) => {
      calls.push([cmd, args]);
      if (cmd === "get_locale") return "en-US";
      if (cmd === "locations_list") return locations;
      if (cmd === "scan_status") return scans;
      if (cmd === "items_search") return search;
      if (cmd === "items_open") return open(args);
      if (cmd === "items_reveal") return null;
      if (cmd === "items_get") return detail(args);
      if (cmd === "preview_open") return preview(args);
      if (cmd === "items_cache_meta") return null;
      if (cmd === "plans_trash") {
        const ids = (args as any).itemIds as number[];
        return { id: "plan-t", kind: "cleanup", expires_at: 0, bytes: 0, issues: [], skipped: [], operations: ids.map((id, index) => ({ index, op: "trash", name: `#${id}`, size: 0, new_name: null })) };
      }
      if (cmd === "items_query") {
        const cursor = (args as any).page.cursor as string | null;
        return pages[cursor === null ? 0 : Number(cursor)] ?? { items: [], next: null };
      }
      return null;
    },
    { shouldMockEvents: true },
  );
  return calls;
}

const called = (calls: Call[], cmd: string) => calls.filter(([c]) => c === cmd).map(([, a]) => a);

function Probe() {
  const { state } = useBrowseState();
  return <output data-testid="location">{String(state.location)}</output>;
}

function renderBrowse(initial?: (update: ReturnType<typeof useBrowseState>["update"]) => void) {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  function Seed() {
    const { update } = useBrowseState();
    initial?.(update);
    return null;
  }
  return render(
    <I18nProvider>
      <QueryClientProvider client={client}>
        <BrowseProvider>
          <Seed />
          <Probe />
          <Sidebar current="browse" onSelect={() => {}} />
          <BrowseScreen />
        </BrowseProvider>
      </QueryClientProvider>
    </I18nProvider>,
  );
}

const list = () => screen.findByRole("listbox", { name: "Files" });
const rows = () => within(screen.getByRole("listbox", { name: "Files" })).getAllByRole("option");

describe("Browse", () => {
  afterEach(() => clearMocks());

  it("lists the Items with their size and date, by name to start with", async () => {
    const calls = backend({ pages: [{ items: [item(1, "invoice.pdf"), item(2, "notes.txt")], next: null }] });
    renderBrowse();
    await list();
    expect(rows().map((r) => r.textContent)).toEqual([
      expect.stringContaining("invoice.pdf"),
      expect.stringContaining("notes.txt"),
    ]);
    expect(rows()[0]).toHaveTextContent("2.5 MB");
    expect(rows()[0]).toHaveTextContent("Jan 15, 2026");
    const [query] = called(calls, "items_query");
    expect(query.sort).toEqual({ field: "name", descending: false });
    expect(query.page.cursor).toBeNull();
  });

  it("asks for the next page when the end of the loaded Items is near", async () => {
    const first = Array.from({ length: 30 }, (_, i) => item(i + 1, `file ${i}.txt`));
    const calls = backend({
      pages: [
        { items: first, next: "1" },
        { items: [item(99, "last.txt")], next: null },
      ],
    });
    renderBrowse();
    await list();
    await waitFor(() => expect(called(calls, "items_query")).toHaveLength(2));
    expect(called(calls, "items_query")[1].page.cursor).toBe("1");
  });

  it("only renders the rows on screen, not every loaded Item", async () => {
    const many = Array.from({ length: 300 }, (_, i) => item(i + 1, `file ${i}.txt`));
    backend({ pages: [{ items: many, next: null }] });
    renderBrowse();
    await list();
    expect(rows().length).toBeGreaterThan(5);
    expect(rows().length).toBeLessThan(60);
  });

  it("announces loading", async () => {
    backend({ pages: [{ items: [item(1, "a.pdf")], next: null }] });
    renderBrowse();
    expect(screen.getByText("Loading files…")).toHaveAttribute("role", "status");
    await list();
  });

  it("sorts and filters through the backend, sending IDs and codes, never paths", async () => {
    const calls = backend({ pages: [{ items: [item(1, "a.pdf")], next: null }] });
    renderBrowse();
    await list();
    fireEvent.change(screen.getByRole("combobox", { name: "Type" }), { target: { value: "pdfs" } });
    fireEvent.change(screen.getByRole("combobox", { name: "Size" }), { target: { value: "large" } });
    fireEvent.change(screen.getByRole("combobox", { name: "Status" }), { target: { value: "placeholder" } });
    fireEvent.change(screen.getByRole("combobox", { name: "Sort by" }), { target: { value: "size" } });
    fireEvent.click(screen.getByRole("button", { name: "Descending order" }));
    await waitFor(() => {
      const last = called(calls, "items_query").at(-1);
      expect(last.sort).toEqual({ field: "size", descending: true });
      expect(last.filter).toMatchObject({
        categories: ["pdfs"],
        min_size: 100_000_001,
        max_size: null,
        statuses: ["placeholder"],
      });
    });
    expect(JSON.stringify(calls)).not.toContain("/Users/zoe");
  });

  it("sorts by a column header, and flips the direction on a second click", async () => {
    const calls = backend({ pages: [{ items: [item(1, "a.pdf")], next: null }] });
    renderBrowse();
    await list();
    fireEvent.click(screen.getByRole("button", { name: /Modified/ }));
    await waitFor(() => expect(called(calls, "items_query").at(-1).sort).toEqual({ field: "modified", descending: true }));
    expect(screen.getByRole("button", { name: /Modified/ })).toHaveTextContent("descending");
    expect(screen.getByRole("button", { name: "Descending order" })).toHaveAttribute("aria-pressed", "true");
    fireEvent.click(screen.getByRole("button", { name: /Modified/ }));
    await waitFor(() => expect(called(calls, "items_query").at(-1).sort.descending).toBe(false));
  });

  it("searches every Location although one is chosen, and only that one when asked", async () => {
    const calls = backend({ locations: [downloads, usb], search: { items: [item(1, "invoice.pdf")], next: null } });
    let update!: ReturnType<typeof useBrowseState>["update"];
    renderBrowse((u) => (update = u));
    fireEvent.click(await screen.findByRole("button", { name: /Downloads/ }));
    await waitFor(() => expect(called(calls, "items_query").at(-1).filter.locations).toEqual([1]));
    expect(screen.queryByRole("group", { name: "Search in" })).toBeNull();

    act(() => update({ search: "inv" }));
    await waitFor(() => expect(called(calls, "items_search").at(-1).filter.locations).toEqual([]));
    const scope = screen.getByRole("group", { name: "Search in" });
    expect(within(scope).getByRole("button", { name: "All locations" })).toHaveAttribute("aria-pressed", "true");

    fireEvent.click(within(scope).getByRole("button", { name: "Only Downloads" }));
    await waitFor(() => expect(called(calls, "items_search").at(-1).filter.locations).toEqual([1]));

    // The next search starts with every folder again; without a search the chosen one is back.
    act(() => update({ search: "" }));
    await waitFor(() => expect(called(calls, "items_query").at(-1).filter.locations).toEqual([1]));
    act(() => update({ search: "tax" }));
    await waitFor(() => expect(called(calls, "items_search").at(-1)).toMatchObject({ text: "tax", filter: { locations: [] } }));
  });

  it("keeps the Location while a typed search still waits to run", async () => {
    const calls = backend({ search: { items: [item(1, "invoice.pdf")], next: null } });
    let update!: ReturnType<typeof useBrowseState>["update"];
    renderBrowse((u) => (update = u));
    fireEvent.click(await screen.findByRole("button", { name: /Downloads/ }));
    await waitFor(() => expect(called(calls, "items_query").at(-1).filter.locations).toEqual([1]));
    const before = called(calls, "items_query").length;
    // The new sort fetches at once, still without the search text.
    act(() => update({ search: "inv", sort: { field: "size", descending: true } }));
    await waitFor(() => expect(called(calls, "items_search")).toHaveLength(1));
    const during = called(calls, "items_query").slice(before);
    expect(during.map((c) => c.filter.locations)).toEqual([[1]]);
  });

  it("narrows a search to a Location clicked in the sidebar", async () => {
    const calls = backend({ locations: [downloads, usb], search: { items: [item(1, "invoice.pdf")], next: null } });
    let update!: ReturnType<typeof useBrowseState>["update"];
    renderBrowse((u) => (update = u));
    const row = await screen.findByRole("button", { name: /Downloads/ });
    act(() => update({ search: "inv" }));
    fireEvent.click(row);
    await waitFor(() => expect(called(calls, "items_search").at(-1)?.filter.locations).toEqual([1]));
    expect(row).toHaveAttribute("aria-pressed", "true");
  });

  it("searches by name with the same filters", async () => {
    const calls = backend({
      pages: [{ items: [item(1, "a.pdf")], next: null }],
      search: { items: [item(5, "holiday.jpg")], next: null },
    });
    renderBrowse((update) => queueMicrotask(() => update({ search: "holi", category: "images" })));
    await screen.findByText("holiday.jpg");
    const [search] = called(calls, "items_search");
    expect(search.text).toBe("holi");
    expect(search.filter.categories).toEqual(["images"]);
  });

  it("selects with the arrow keys, and leaves Space alone", async () => {
    backend({ pages: [{ items: [item(1, "a.txt"), item(2, "b.txt"), item(3, "c.txt")], next: null }] });
    renderBrowse();
    const box = await list();
    box.focus();
    const selected = () => rows().filter((r) => r.getAttribute("aria-selected") === "true").map((r) => r.textContent);
    expect(selected()).toEqual([]);
    fireEvent.keyDown(box, { key: "ArrowDown" });
    expect(selected()).toEqual([expect.stringContaining("a.txt")]);
    fireEvent.keyDown(box, { key: "ArrowDown" });
    expect(box).toHaveAttribute("aria-activedescendant", "item-2");
    fireEvent.keyDown(box, { key: "ArrowUp" });
    expect(box).toHaveAttribute("aria-activedescendant", "item-1");
    fireEvent.keyDown(box, { key: "End" });
    expect(box).toHaveAttribute("aria-activedescendant", "item-3");
    // Space is Quick Look (K-3.4): nothing yet.
    expect(fireEvent.keyDown(box, { key: " " })).toBe(false); // default prevented: no page scroll
    expect(box).toHaveAttribute("aria-activedescendant", "item-3");
  });

  it("opens the selected Item with Enter, sending only its ID, and reveals it with R", async () => {
    const calls = backend({ pages: [{ items: [item(1, "a.txt"), item(2, "b.txt")], next: null }] });
    renderBrowse();
    const box = await list();
    box.focus();
    fireEvent.keyDown(box, { key: "Enter" }); // nothing selected yet
    expect(called(calls, "items_open")).toEqual([]);
    fireEvent.keyDown(box, { key: "ArrowDown" });
    fireEvent.keyDown(box, { key: "ArrowDown" });
    fireEvent.keyDown(box, { key: "Enter" });
    await waitFor(() => expect(called(calls, "items_open")).toEqual([{ id: 2, token: null }]));
    fireEvent.keyDown(box, { key: "r" });
    await waitFor(() => expect(called(calls, "items_reveal")).toEqual([{ id: 2 }]));
    fireEvent.doubleClick(rows()[0]!);
    await waitFor(() => expect(called(calls, "items_open")).toHaveLength(2));
    fireEvent.click(screen.getByRole("button", { name: /Show in folder/ }));
    await waitFor(() => expect(called(calls, "items_reveal")).toHaveLength(2));
  });

  it("opens a folder in Kipple, not in the file manager, and goes back with the folder selected", async () => {
    const page = { items: [item(5, "Films", { kind: "dir" }), item(6, "a.txt")], next: null };
    const calls = backend({ pages: [page] });
    renderBrowse();
    fireEvent.click(await screen.findByRole("button", { name: /Downloads/ }));
    await list();
    fireEvent.doubleClick(rows()[0]!);
    const path = await screen.findByRole("navigation", { name: "Folder path" });
    expect(path).toHaveTextContent("DownloadsFilms");
    await waitFor(() => expect(called(calls, "items_query").at(-1).filter).toMatchObject({ locations: [1], folder: 5 }));
    expect(called(calls, "items_open")).toEqual([]);
    fireEvent.click(within(path).getByRole("button", { name: "Back to the folder above" }));
    expect(screen.queryByRole("navigation", { name: "Folder path" })).toBeNull();
    // Each folder has its own list: no row of the folder before stays to click on.
    await waitFor(() => expect(screen.getByRole("listbox", { name: "Files" })).toHaveAttribute("aria-activedescendant", "item-5"));
    expect(await list()).toHaveFocus();
    // The same with the keyboard.
    fireEvent.keyDown(await list(), { key: "Enter" });
    await screen.findByRole("navigation", { name: "Folder path" });
    fireEvent.keyDown(await list(), { key: "ArrowUp", altKey: true });
    expect(screen.queryByRole("navigation", { name: "Folder path" })).toBeNull();
  });

  it("opens the Move to Trash dry run with Delete, but not for an online-only file", async () => {
    const calls = backend({ pages: [{ items: [item(1, "a.txt"), item(2, "cloud.txt", { is_placeholder: true })], next: null }] });
    renderBrowse();
    const box = await list();
    box.focus();
    fireEvent.keyDown(box, { key: "ArrowDown" });
    fireEvent.keyDown(box, { key: "Delete" });
    await waitFor(() => expect(called(calls, "plans_trash")).toEqual([{ itemIds: [1] }]));
    expect(await screen.findByRole("button", { name: "Move 1 file to the Trash" })).toBeInTheDocument();
    fireEvent.keyDown(screen.getByRole("dialog"), { key: "Escape" });
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());

    box.focus();
    fireEvent.keyDown(box, { key: "ArrowDown" });
    expect(screen.getByRole("button", { name: /Move to Trash/ })).toBeDisabled();
    fireEvent.keyDown(box, { key: "Backspace" });
    expect(called(calls, "plans_trash")).toHaveLength(1);
  });

  it("asks before opening what the backend flags, and confirms with its token", async () => {
    const answers = [
      { opened: false, confirm: { token: "t-1", risk: "installer", name: "Setup.exe", placeholder: true } },
      { opened: true, confirm: null },
    ];
    const calls = backend({
      pages: [{ items: [item(1, "Setup.exe", { category: "installers" })], next: null }],
      open: () => answers.shift(),
    });
    renderBrowse();
    const box = await list();
    box.focus();
    fireEvent.keyDown(box, { key: "ArrowDown" });
    fireEvent.keyDown(box, { key: "Enter" });
    const dialog = await screen.findByRole("dialog", { name: "Open this installer?" });
    expect(dialog).toHaveTextContent("Setup.exe is an installer");
    expect(dialog).toHaveTextContent("downloads it first");
    expect(called(calls, "items_open")).toHaveLength(1);
    expect(within(dialog).getByRole("button", { name: "Cancel" })).toHaveFocus();
    fireEvent.click(within(dialog).getByRole("button", { name: "Open anyway" }));
    await waitFor(() => expect(called(calls, "items_open")[1]).toEqual({ id: 1, token: "t-1" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
  });

  it("closes the confirmation with Escape and opens nothing", async () => {
    const calls = backend({
      pages: [{ items: [item(1, "run.sh")], next: null }],
      open: () => ({ opened: false, confirm: { token: "t", risk: "script", name: "run.sh", placeholder: false } }),
    });
    renderBrowse();
    const box = await list();
    box.focus();
    fireEvent.keyDown(box, { key: "ArrowDown" });
    fireEvent.keyDown(box, { key: "Enter" });
    fireEvent.keyDown(await screen.findByRole("dialog"), { key: "Escape" });
    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
    expect(called(calls, "items_open")).toHaveLength(1);
  });

  it("ignores Enter and R when held down or combined with a modifier", async () => {
    const calls = backend({ pages: [{ items: [item(1, "a.txt")], next: null }] });
    renderBrowse();
    const box = await list();
    box.focus();
    fireEvent.keyDown(box, { key: "ArrowDown" });
    fireEvent.keyDown(box, { key: "Enter", repeat: true });
    fireEvent.keyDown(box, { key: "r", repeat: true });
    for (const mod of ["ctrlKey", "metaKey", "altKey", "shiftKey"]) {
      fireEvent.keyDown(box, { key: "Enter", [mod]: true });
      fireEvent.keyDown(box, { key: "r", [mod]: true });
    }
    await new Promise((r) => setTimeout(r, 20));
    expect(called(calls, "items_open")).toEqual([]);
    expect(called(calls, "items_reveal")).toEqual([]);
  });

  it("opens nothing when the user cancels", async () => {
    const calls = backend({
      pages: [{ items: [item(1, "run.sh")], next: null }],
      open: () => ({ opened: false, confirm: { token: "t", risk: "script", name: "run.sh", placeholder: false } }),
    });
    renderBrowse();
    const box = await list();
    box.focus();
    fireEvent.keyDown(box, { key: "ArrowDown" });
    fireEvent.keyDown(box, { key: "Enter" });
    const dialog = await screen.findByRole("dialog");
    fireEvent.click(within(dialog).getByRole("button", { name: "Cancel" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
    expect(called(calls, "items_open")).toHaveLength(1);
  });

  it("says why an Item could not be opened", async () => {
    backend({
      pages: [{ items: [item(1, "a.txt")], next: null }],
      open: () => {
        throw { code: "item_missing", params: {} };
      },
    });
    renderBrowse();
    const box = await list();
    box.focus();
    fireEvent.keyDown(box, { key: "ArrowDown" });
    fireEvent.keyDown(box, { key: "Enter" });
    expect(await screen.findByRole("alert")).toHaveTextContent("This file is gone");
  });

  it("switches to a grid with the same selection keys", async () => {
    backend({ pages: [{ items: [item(1, "a.txt"), item(2, "b.txt")], next: null }] });
    renderBrowse();
    await list();
    fireEvent.click(screen.getByRole("button", { name: "Grid" }));
    const box = await list();
    expect(screen.getByRole("button", { name: "Grid" })).toHaveAttribute("aria-pressed", "true");
    fireEvent.keyDown(box, { key: "ArrowRight" });
    fireEvent.keyDown(box, { key: "ArrowRight" });
    expect(box).toHaveAttribute("aria-activedescendant", "item-2");
  });

  it("marks cloud-only and offline Items", async () => {
    backend({
      pages: [
        {
          items: [item(1, "cloud.docx", { is_placeholder: true }), item(2, "usb.txt", { offline: true })],
          next: null,
        },
      ],
    });
    renderBrowse();
    await list();
    expect(within(rows()[0]!).getByRole("img", { name: "Online only" })).toBeInTheDocument();
    expect(within(rows()[1]!).getByRole("img", { name: "Offline" })).toBeInTheDocument();
  });

  it("says why the list is empty: no Locations, nothing scanned yet, or no match", async () => {
    backend({ locations: [], pages: [{ items: [], next: null }] });
    const none = renderBrowse();
    expect(await screen.findByText("No locations yet")).toBeInTheDocument();
    none.unmount();
    clearMocks();

    backend({ pages: [{ items: [], next: null }] });
    const scanning = renderBrowse();
    expect(await screen.findByText("Nothing in the index yet")).toBeInTheDocument();
    fireEvent.change(screen.getByRole("combobox", { name: "Type" }), { target: { value: "audio" } });
    expect(await screen.findByText("No matching files")).toBeInTheDocument();
    scanning.unmount();
  });

  it("shows a backend error with a way to retry", async () => {
    mockIPC((cmd) => {
      if (cmd === "items_query") throw { code: "items_query_failed", params: {} };
      if (cmd === "locations_list") return [downloads];
      if (cmd === "scan_status") return [];
      return "en-US";
    });
    renderBrowse();
    expect(await screen.findByRole("alert")).toHaveTextContent("Kipple couldn't read the file list.");
    expect(screen.getByRole("button", { name: "Try again" })).toBeInTheDocument();
  });

  describe("scan progress", () => {
    it("shows what is being scanned, from the first status and from events", async () => {
      backend({
        pages: [{ items: [], next: null }],
        scans: [{ location_id: 1, phase: "running", items: 1234, added: 0, updated: 0, removed: 0, unreadable: 0, failure: null }],
      });
      renderBrowse();
      expect(await screen.findByText("Scanning Downloads: 1,234 items so far")).toBeInTheDocument();
      await act(async () => {
        await emit("scan-progress", {
          scans: [{ location_id: 1, phase: "running", items: 5678, added: 0, updated: 0, removed: 0, unreadable: 0, failure: null }],
        });
      });
      expect(await screen.findByText("Scanning Downloads: 5,678 items so far")).toBeInTheDocument();
      await act(async () => {
        await emit("scan-progress", {
          scans: [{ location_id: 1, phase: "done", items: 5678, added: 0, updated: 0, removed: 0, unreadable: 0, failure: null }],
        });
      });
      await waitFor(() => expect(screen.queryByText(/Scanning Downloads/)).toBeNull());
    });

    it("shows a failed scan with its reason", async () => {
      backend({
        scans: [{ location_id: 1, phase: "failed", items: 0, added: 0, updated: 0, removed: 0, unreadable: 0, failure: "scan_offline" }],
      });
      renderBrowse();
      expect(await screen.findByText("Downloads isn't connected, so it wasn't scanned.")).toBeInTheDocument();
    });

    it("refetches only the first page when the index changed, not every page and not on every report", async () => {
      const first = Array.from({ length: 30 }, (_, i) => item(i + 1, `file ${i}.txt`));
      const calls = backend({
        pages: [
          { items: first, next: "1" },
          { items: [item(99, "last.txt")], next: null },
        ],
      });
      renderBrowse();
      await list();
      await waitFor(() => expect(called(calls, "items_query")).toHaveLength(2));
      const before = called(calls, "items_query").length;
      await act(async () => {
        await emit("index-changed", { location_ids: [1] });
        await emit("index-changed", { location_ids: [1] });
      });
      await waitFor(() => expect(called(calls, "items_query").length).toBeGreaterThan(before), { timeout: 4000 });
      const again = called(calls, "items_query").slice(before);
      expect(again[0].page.cursor).toBeNull();
      // The second page is only fetched again when the user scrolls to it, not by the refetch.
      expect(again.filter((c) => c.page.cursor === null)).toHaveLength(1);
    });
  });

  describe("sidebar Locations", () => {
    it("shows each Location with an online or offline dot", async () => {
      backend({ locations: [downloads, usb] });
      renderBrowse();
      const group = await screen.findByRole("region", { name: "Locations" });
      const dot = (name: string) => within(within(group).getByRole("button", { name: new RegExp(name) })).getByRole("img");
      expect(dot("Downloads")).toHaveAccessibleName("Online");
      expect(dot("Photos")).toHaveAccessibleName("Offline");
    });

    it("filters the list to one Location by its ID, and back to all", async () => {
      const calls = backend({ locations: [downloads, usb] });
      renderBrowse();
      const group = await screen.findByRole("region", { name: "Locations" });
      fireEvent.click(within(group).getByRole("button", { name: /Photos/ }));
      await waitFor(() => expect(called(calls, "items_query").at(-1).filter.locations).toEqual([2]));
      expect(screen.getByTestId("location")).toHaveTextContent("2");
      fireEvent.click(within(group).getByRole("button", { name: "All locations" }));
      await waitFor(() => expect(called(calls, "items_query").at(-1).filter.locations).toEqual([]));
    });

    it("updates a dot when the backend says a drive came or went", async () => {
      let online = false;
      const calls: Call[] = [];
      mockIPC(
        (cmd, args) => {
          calls.push([cmd, args]);
          if (cmd === "locations_list") return [{ ...usb, online }];
          if (cmd === "items_query") return { items: [], next: null };
          if (cmd === "scan_status") return [];
          return "en-US";
        },
        { shouldMockEvents: true },
      );
      renderBrowse();
      const group = await screen.findByRole("region", { name: "Locations" });
      expect(within(group).getByRole("img")).toHaveAccessibleName("Offline");
      online = true;
      await act(async () => {
        await emit("location-online-changed", { locations: [{ ...usb, online }] });
      });
      await waitFor(() => expect(within(group).getByRole("img")).toHaveAccessibleName("Online"));
    });
  });

  describe("quick look", () => {
    const two = { pages: [{ items: [item(1, "invoice.pdf"), item(2, "notes.txt")], next: null }] };

    it("shows the preview and the metadata of the selected Item; Space, Escape and the Preview button hide and show them", async () => {
      const calls = backend({
        ...two,
        detail: (args) => ({
          ...baseDetail,
          item: item(args.id, "invoice.pdf", { created: Date.UTC(2026, 0, 2), last_used: Date.UTC(2026, 1, 3) }),
          pages: 12,
          width: 640,
          height: 480,
          camera_make: "Acme",
          camera_model: "X1",
          duration_seconds: 93,
        }),
      });
      renderBrowse();
      const box = await list();
      fireEvent.keyDown(box, { key: "ArrowDown" });
      const panel = await screen.findByRole("complementary", { name: "Quick look" });
      expect(called(calls, "preview_open")).toEqual([{ itemId: 1 }]);
      const details = await within(panel).findByRole("region", { name: "File details" });
      expect(details).toHaveTextContent("Size2.5 MB");
      expect(details).toHaveTextContent("Created" + "Jan 2, 2026");
      expect(details).toHaveTextContent("Downloaded fromhttps://example.org/files/invoice.pdf");
      expect(details).toHaveTextContent("Last usedFeb 3, 2026");
      expect(details).toHaveTextContent("(Spotlight)");
      expect(details).toHaveTextContent("640 × 480");
      expect(details).toHaveTextContent("CameraAcme X1");
      expect(details).toHaveTextContent("Duration1:33");
      expect(details).toHaveTextContent("Pages12");
      // The origin is text, never a link the webview could follow.
      expect(within(details).queryByRole("link")).toBeNull();
      fireEvent.keyDown(box, { key: "Escape" });
      expect(screen.queryByRole("complementary", { name: "Quick look" })).toBeNull();
      fireEvent.keyDown(box, { key: " " });
      await screen.findByRole("complementary", { name: "Quick look" });
      fireEvent.keyDown(box, { key: " " });
      expect(screen.queryByRole("complementary", { name: "Quick look" })).toBeNull();
      const toggle = screen.getByRole("button", { name: "Preview" });
      expect(toggle).toHaveAttribute("aria-pressed", "false");
      fireEvent.click(toggle);
      await screen.findByRole("complementary", { name: "Quick look" });
      expect(toggle).toHaveAttribute("aria-pressed", "true");
    });

    it("caches the duration the player reports, proving the Item by its preview URL, and Escape in the player doesn't close the panel", async () => {
      const calls = backend({
        ...two,
        preview: () => ({ url: "kipple-preview://localhost/0123456789abcdef0123456789abcdef", kind: "video", mime: "video/mp4", size: 10 }),
      });
      renderBrowse();
      const box = await list();
      fireEvent.keyDown(box, { key: "ArrowDown" });
      const panel = await screen.findByRole("complementary", { name: "Quick look" });
      const video = await waitFor(() => {
        const v = panel.querySelector("video");
        if (!v) throw new Error("no video yet");
        return v;
      });
      Object.defineProperty(video, "duration", { value: 3725.2 });
      fireEvent.loadedMetadata(video);
      await waitFor(() =>
        expect(called(calls, "items_cache_meta")).toEqual([
          { url: "kipple-preview://localhost/0123456789abcdef0123456789abcdef", pages: null, durationSeconds: 3725 },
        ]),
      );
      fireEvent.keyDown(video, { key: "Escape" });
      expect(screen.getByRole("complementary", { name: "Quick look" })).toBeInTheDocument();
    });

    it("shows a folder's details without asking for a preview, and closing gives the focus to the files", async () => {
      const folder = item(5, "Films", { kind: "dir" });
      const calls = backend({ pages: [{ items: [folder], next: null }], detail: () => ({ ...baseDetail, item: folder }) });
      renderBrowse();
      const box = await list();
      fireEvent.keyDown(box, { key: "ArrowDown" });
      const panel = await screen.findByRole("complementary", { name: "Quick look" });
      expect(await within(panel).findByRole("region", { name: "File details" })).toHaveTextContent("Films");
      expect(called(calls, "preview_open")).toEqual([]);
      fireEvent.click(within(panel).getByRole("button", { name: "Close quick look" }));
      expect(box).toHaveFocus();
    });

    it("asks only for the Item a held arrow key stops on", async () => {
      const items = [1, 2, 3, 4].map((id) => item(id, `${id}.pdf`));
      const calls = backend({ pages: [{ items, next: null }], detail: (args) => ({ ...baseDetail, item: item(args.id, "x.pdf") }) });
      renderBrowse();
      const box = await list();
      for (let i = 0; i < 4; i++) fireEvent.keyDown(box, { key: "ArrowDown" });
      await waitFor(() => expect(called(calls, "preview_open")).toContainEqual({ itemId: 4 }));
      expect(called(calls, "preview_open")).toEqual([{ itemId: 1 }, { itemId: 4 }]);
    });

    it("follows the arrow keys from Item to Item", async () => {
      const calls = backend(two);
      renderBrowse();
      const box = await list();
      fireEvent.keyDown(box, { key: "ArrowDown" });
      await screen.findByRole("complementary", { name: "Quick look" });
      fireEvent.keyDown(box, { key: "ArrowDown" });
      await waitFor(() => expect(called(calls, "preview_open")).toEqual([{ itemId: 1 }, { itemId: 2 }]));
    });

    it("says why there is no preview for a cloud-only or offline file, and still shows the details", async () => {
      backend({
        pages: [{ items: [item(1, "cloud.pdf", { is_placeholder: true, offline: true })], next: null }],
        detail: (args) => ({ ...baseDetail, item: item(args.id, "cloud.pdf", { is_placeholder: true, offline: true }) }),
        preview: () => {
          throw { code: "preview_placeholder", params: {} };
        },
      });
      renderBrowse();
      const box = await list();
      fireEvent.keyDown(box, { key: "ArrowDown" });
      const panel = await screen.findByRole("complementary", { name: "Quick look" });
      expect(await within(panel).findByText(/stored online only. Kipple doesn't download it to show a preview/)).toBeInTheDocument();
      expect(await within(panel).findByText("The drive of this file isn't connected.")).toBeInTheDocument();
    });

    it("'Open in default app' goes through the same open flow as Enter", async () => {
      const calls = backend({
        ...two,
        preview: () => {
          throw { code: "preview_unsupported", params: {} };
        },
      });
      renderBrowse();
      const box = await list();
      fireEvent.keyDown(box, { key: "ArrowDown" });
      fireEvent.click(await screen.findByRole("button", { name: "Open in default app" }));
      await waitFor(() => expect(called(calls, "items_open")).toEqual([{ id: 1, token: null }]));
    });
  });
});
