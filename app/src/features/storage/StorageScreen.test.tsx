// SPDX-License-Identifier: GPL-3.0-or-later
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { emit } from "@tauri-apps/api/event";
import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

import type { ContainersView, DiskView, LocationView, PlanView, SpaceView, StorageAtInput, StorageEntryView, StorageLevelView } from "../../bindings";
import { I18nProvider } from "../../i18n/I18nProvider";
import { FeedbackProvider } from "../feedback/FeedbackProvider";
import { StorageScreen } from "./StorageScreen";

const downloads: LocationView = {
  id: 1,
  kind: "downloads",
  path: "/Users/zoe/Downloads",
  enabled: true,
  online: true,
  in_sync_root: false,
  can_trash: true,
};
const entry = (extra: Partial<StorageEntryView>): StorageEntryView => ({
  location_id: 1,
  item_id: null,
  name: "",
  kind: "dir",
  category: "other",
  bytes: 5_000_000,
  files: 2,
  ...extra,
});
const level = (entries: StorageEntryView[], extra: Partial<StorageLevelView> = {}): StorageLevelView => ({
  bytes: 5_000_000,
  files: 2,
  entries,
  rest: 0,
  rest_bytes: 0,
  categories: [],
  ...extra,
});

const space: SpaceView = {
  caches: [
    { id: "npm", name: "npm", effect: "downloaded", bytes: 3e9, in_use: false },
    { id: "jetbrains", name: "JetBrains IDEs", effect: "rebuilt", bytes: 2e9, in_use: false },
    { id: "arc", name: "Arc", effect: "downloaded", bytes: 1e9, in_use: true },
    { id: "docker", name: "Docker", effect: "own_tool", bytes: 9e9, in_use: false },
  ],
  other: [{ name: "com.example", bytes: 5e8 }],
  other_rest: 0,
  since: null,
};
const disk: DiskView = {
  measured_at: 0,
  used: 0,
  total: 1e12,
  parts: [
    { key: "containers:Colima", name: "Colima", kind: "containers", bytes: 132e9 },
    { key: "apps:", name: "", kind: "apps", bytes: 44e9 },
  ],
  smaller: 1e9,
  unseen: 2e9,
};
const containers: ContainersView = {
  engines: [
    {
      id: "e1",
      name: "Colima",
      build_cache: 3e9,
      unnamed_images: { count: 2, bytes: 1e9 },
      cache_volumes: [{ name: "shop-gocache", bytes: 1e9 }],
      build_volumes: [{ name: "shop-target", bytes: 7e9 }],
      other_volumes: { count: 1, bytes: 5e7 },
      unused_images: { count: 0, bytes: 0 },
    },
  ],
  stopped: [],
};
const plan: PlanView = { id: "p", kind: "cleanup", expires_at: 0, operations: [], issues: [], skipped: [], bytes: 0 };

function renderStorage(answer: (at: StorageAtInput) => StorageLevelView, disksFail = false, view = "Map of your folders") {
  const calls: [string, unknown][] = [];
  mockIPC(
    (cmd, args) => {
      calls.push([cmd, args]);
      if (cmd === "get_locale") return "en-US";
      if (cmd === "locations_list") return [downloads];
      if (cmd === "storage_disks" && disksFail) throw { code: "items_query_failed", params: {} };
      if (cmd === "storage_disks") return [{ location_ids: [1], total: 1000, free: 50 }];
      if (cmd === "preview_open" || cmd === "items_get") throw { code: "preview_unsupported", params: {} };
      if (cmd === "space_overview") return space;
      if (cmd === "containers_look") return containers;
      if (cmd === "containers_clean") return { bytes: 5e9, incomplete: true };
      if (cmd === "space_disk") return { ...disk, used: (args as { again: boolean }).again ? 5e11 : 4e11 };
      if (cmd === "plans_caches") return { ...plan, id: "p1" };
      if (cmd === "storage_level") return answer((args as { at: StorageAtInput }).at);
      return null;
    },
    { shouldMockEvents: true },
  );
  render(
    <I18nProvider>
      <QueryClientProvider client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}>
        <FeedbackProvider>
          <StorageScreen />
        </FeedbackProvider>
      </QueryClientProvider>
    </I18nProvider>,
  );
  fireEvent.click(screen.getByRole("button", { name: view }));
  return calls;
}

const path = () => within(screen.getByRole("navigation", { name: "Where you are" })).getAllByRole("button").map((b) => b.textContent);

describe("Storage", () => {
  afterEach(() => {
    vi.useRealTimers();
    clearMocks();
  });

  it("says what fills the whole disk, shows a part by its key, and measures again on request", async () => {
    const calls = renderStorage(() => level([]), false, "Why is my disk full?");
    const region = await screen.findByRole("region", { name: "What fills your whole disk: 400 GB of 1 TB used" });
    expect(within(region).getByText(/^Containers and virtual machines/)).toBeInTheDocument();
    expect(within(region).getByText("Installed apps")).toBeInTheDocument();
    fireEvent.click(within(region).getByRole("button", { name: "Show Colima in your file manager" }));
    await waitFor(() => expect(calls).toContainEqual(["space_disk_reveal", { part: "containers:Colima" }]));
    fireEvent.click(within(region).getByRole("button", { name: "Measure the disk again" }));
    expect(await screen.findByRole("region", { name: /500 GB of 1 TB/ })).toBeInTheDocument();
  });

  it("cleans up containers only after a yes, and only what was picked and shown", async () => {
    const calls = renderStorage(() => level([]), false, "Why is my disk full?");
    const card = await screen.findByRole("region", { name: "Containers in Colima" });
    const sent = () => calls.filter(([cmd]) => cmd === "containers_clean").map(([, args]) => args);
    // Build output is known by its name only: not picked beforehand.
    expect(within(card).getByRole("checkbox", { name: "1 volume with build output" })).not.toBeChecked();
    fireEvent.click(within(card).getByRole("checkbox", { name: "2 old images without a name" }));
    fireEvent.click(within(card).getByRole("button", { name: "Clean up 4 GB…" }));
    const dialog = await screen.findByRole("dialog", { name: "Clean up 4 GB in Colima?" });
    expect(within(dialog).getAllByRole("listitem").map((l) => l.textContent)).toEqual(["Build cache", "shop-gocache"]);
    fireEvent.click(within(dialog).getByRole("button", { name: "Cancel" }));
    expect(sent()).toEqual([]);
    fireEvent.click(within(card).getByRole("button", { name: "Clean up 4 GB…" }));
    fireEvent.click(await screen.findByRole("button", { name: "Remove for good" }));
    expect(await screen.findByText(/^About 5 GB removed from Colima\. Some of it is still there/)).toBeInTheDocument();
    expect(sent()).toEqual([{ pick: { engine: "e1", build_cache: true, unnamed_images: false, volumes: ["shop-gocache"] } }]);
  });

  it("opens a Location and a folder by ID, and never sends a path", async () => {
    const calls = renderStorage((at) =>
      at.kind === "all"
        ? level([entry({})])
        : at.kind === "location"
          ? level([entry({ item_id: 7, name: "Films" })], { rest: 3, rest_bytes: 1000 })
          : level([entry({ item_id: 8, name: "trip.mp4", kind: "file", category: "videos" })]),
    );
    expect(await screen.findByText("50 B free of 1 KB")).toBeInTheDocument();
    expect(screen.getByText("In your folders: Downloads")).toBeInTheDocument();
    fireEvent.click(await screen.findByRole("button", { name: /^Downloads/ }));
    const films = await screen.findByRole("button", { name: /^Films/ });
    films.focus();
    fireEvent.click(films);
    // The button that opened it is gone: the focus is on where you are now.
    expect(screen.getByRole("button", { name: "Films" })).toHaveFocus();
    // A file opens its preview, not a level.
    fireEvent.click(await screen.findByRole("button", { name: /^trip\.mp4/ }));
    const preview = await screen.findByRole("dialog", { name: "trip.mp4" });
    expect(calls).toContainEqual(["preview_open", { itemId: 8 }]);
    fireEvent.click(within(preview).getByRole("button", { name: "Close quick look" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(screen.getByRole("button", { name: "Films" })).toHaveFocus();
    expect(path()).toEqual(["All locations", "Downloads", "Films"]);
    expect(calls.filter(([cmd]) => cmd === "storage_level").map(([, args]) => args)).toEqual([
      { at: { kind: "all" } },
      { at: { kind: "location", id: 1 } },
      { at: { kind: "item", id: 7 } },
    ]);
  });

  it("goes a level up when the folder is gone", async () => {
    renderStorage((at) => {
      if (at.kind === "item") throw { code: "storage_not_found", params: {} };
      return at.kind === "all" ? level([entry({})]) : level([entry({ item_id: 7, name: "Films" })]);
    });
    fireEvent.click(await screen.findByRole("button", { name: /^Downloads/ }));
    fireEvent.click(await screen.findByRole("button", { name: /^Films/ }));
    await waitFor(() => expect(path()).toEqual(["All locations", "Downloads"]));
    expect(screen.queryByRole("alert")).toBeNull();
  });

  it("cleans up only caches it knows and that aren't in use, by ID", async () => {
    const calls = renderStorage(() => level([]), false, "Why is my disk full?");
    expect(await screen.findByText("Caches you can clean up: 6 GB")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Clean up Arc…" })).toBeDisabled();
    expect(screen.getByRole("button", { name: "Clean up Arc…" })).toHaveAccessibleDescription("Close Arc first");
    expect(screen.queryByRole("button", { name: "Clean up Docker…" })).toBeNull();
    expect(screen.getByText(/^This is the first look/)).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Clean up all, 5 GB" }));
    expect(await screen.findByRole("dialog", { name: "Clean up npm and JetBrains IDEs?" })).toBeInTheDocument();
    expect(calls).toContainEqual(["plans_caches", { ids: ["npm", "jetbrains"] }]);
    expect(calls.some(([cmd]) => cmd === "plans_apply")).toBe(false);
  });

  it("keeps the disks on screen when there is nothing to map", async () => {
    renderStorage(() => level([], { bytes: 0, files: 0 }));
    expect(await screen.findByText("Nothing to map yet")).toBeInTheDocument();
    expect(await screen.findByText("50 B free of 1 KB")).toBeInTheDocument();
  });

  it("splits a disk in your folders, everything else and free", async () => {
    renderStorage(() => level([entry({ location_id: 1, item_id: null, bytes: 150 })]));
    const disks = within(await screen.findByRole("list", { name: "Disks" }));
    expect((await disks.findByText("In your folders: Downloads")).closest("li")).toHaveTextContent("150 B");
    expect(disks.getByText(/^Everything else/).closest("li")).toHaveTextContent("800 B");
    expect(disks.getByText("Free").closest("li")).toHaveTextContent("50 B");
  });

  it("reads the free space again when the user comes back", async () => {
    const calls = renderStorage(() => level([entry({})]));
    await screen.findByText("50 B free of 1 KB");
    const count = () => calls.filter(([cmd]) => cmd === "storage_disks").length;
    const before = count();
    fireEvent.focus(window);
    await waitFor(() => expect(count()).toBe(before + 1));
  });

  it("says so when the free space can't be read", async () => {
    renderStorage(() => level([entry({})]), true);
    expect(await screen.findByText("Kipple couldn't read the free space.")).toBeInTheDocument();
    expect(await screen.findByRole("button", { name: /^Downloads/ })).toBeInTheDocument();
  });

  it("waits for a running request before it refreshes, and doesn't miss the change", async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    let answer: (level: StorageLevelView) => void = () => {};
    let slow = false;
    const calls = renderStorage(() =>
      slow ? (new Promise<StorageLevelView>((resolve) => (answer = resolve)) as unknown as StorageLevelView) : level([entry({})]),
    );
    const asked = () => calls.filter(([cmd]) => cmd === "storage_level").length;
    await screen.findByRole("button", { name: /^Downloads/ });
    slow = true;
    await act(() => emit("index-changed", { location_ids: [1] }));
    await act(() => vi.advanceTimersByTimeAsync(2100));
    expect(asked()).toBe(2);
    await act(() => emit("index-changed", { location_ids: [1] }));
    await act(() => vi.advanceTimersByTimeAsync(4100));
    expect(asked()).toBe(2);
    await act(async () => answer(level([entry({})])));
    await act(() => vi.advanceTimersByTimeAsync(2100));
    expect(asked()).toBe(3);
  });

  it("says so when the sizes can't be read, and tries again", async () => {
    let fail = true;
    renderStorage(() => {
      if (fail) throw { code: "items_query_failed", params: {} };
      return level([entry({})]);
    });
    expect(await screen.findByRole("alert")).toHaveTextContent("Kipple couldn't add up the sizes.");
    fail = false;
    fireEvent.click(screen.getByRole("button", { name: "Try again" }));
    expect(await screen.findByRole("button", { name: /^Downloads/ })).toBeInTheDocument();
  });
});
