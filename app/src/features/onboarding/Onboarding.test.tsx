// SPDX-License-Identifier: GPL-3.0-or-later
import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { emit } from "@tauri-apps/api/event";
import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

import App from "../../App";
import type { CandidatesSummary, DefaultFolderView, LocationView, OnboardingStep, ScanView } from "../../bindings";
import { I18nProvider } from "../../i18n/I18nProvider";
import { resetAppearanceStore } from "../../theme/useAppearance";
import { PermissionsGuide } from "./PermissionsStep";

const defaults: DefaultFolderView[] = [
  { folder: "desktop", available: true, in_sync_root: false },
  { folder: "downloads", available: true, in_sync_root: false },
  { folder: "documents", available: true, in_sync_root: true },
  { folder: "pictures", available: true, in_sync_root: false },
  { folder: "music", available: false, in_sync_root: false },
  { folder: "videos", available: true, in_sync_root: false },
];

const location = (id: number, kind: string, extra: Partial<LocationView> = {}): LocationView => ({
  id,
  kind,
  path: `/Users/zoe/${kind}`,
  enabled: true,
  online: true,
  in_sync_root: false,
  can_trash: true,
  ...extra,
});

interface World {
  step: OnboardingStep;
  locations: LocationView[];
  scans: ScanView[];
  calls: [string, any][];
  summary?: CandidatesSummary;
}

/** A fake backend that keeps the settings and locations it is told about. */
function backend(step: OnboardingStep, start: Partial<World> = {}) {
  const world: World = { step, locations: [], scans: [], calls: [], ...start };
  const settings = () => ({
    language: "system",
    launch_at_login: false,
    keep_in_tray: false, keep_clean: false, clean_limit_gb: 20,
    update_check: false,
    thresholds: {},
    portable: false,
    onboarding: world.step,
  });
  mockIPC(
    (cmd, args: any) => {
      world.calls.push([cmd, args]);
      switch (cmd) {
        case "get_locale":
          return "en-US";
        case "get_appearance":
          return { preference: "system", effective: "light" };
        case "app_info":
          return { version: "1.0.0", os: "macos" };
        case "settings_get":
          return settings();
        case "settings_set":
          if (args.patch.onboarding) world.step = args.patch.onboarding;
          return settings();
        case "locations_defaults":
          return defaults;
        case "locations_list":
          return world.locations;
        case "locations_add_default": {
          const added = location(world.locations.length + 1, args.folder);
          world.locations.push(added);
          return added;
        }
        case "locations_set_enabled": {
          const l = world.locations.find((x) => x.id === args.id)!;
          l.enabled = args.enabled;
          return l;
        }
        case "locations_add_via_dialog": {
          const added = location(world.locations.length + 1, "custom", { path: "/Users/zoe/OneDrive/Work", in_sync_root: true });
          world.locations.push(added);
          return added;
        }
        case "scan_status":
          return world.scans;
        case "permissions_status":
          return { full_disk_access: false, controlled_folder_access: null };
        case "candidates_summary":
          return world.summary ?? null;
        case "candidates_query":
          return { candidates: [], next: null };
        case "duplicates_groups":
          return { groups: [], next: null };
        case "items_query":
        case "items_search":
          return { items: [], next: null };
        default:
          return null;
      }
    },
    { shouldMockEvents: true },
  );
  return world;
}

const called = (world: World, cmd: string) => world.calls.filter(([c]) => c === cmd).map(([, a]) => a);

function renderApp() {
  return render(
    <I18nProvider>
      <App />
    </I18nProvider>,
  );
}

const heading = (name: string) => screen.findByRole("heading", { level: 1, name });
const button = (name: string | RegExp) => screen.getByRole("button", { name });

describe("Onboarding", () => {
  afterEach(() => {
    resetAppearanceStore();
    clearMocks();
    vi.restoreAllMocks();
  });

  it("is shown on a first launch instead of the app, starting with the welcome", async () => {
    backend("welcome");
    renderApp();
    expect(await heading("Fight the kipple.")).toBeInTheDocument();
    expect(screen.queryByRole("navigation")).not.toBeInTheDocument();
  });

  it("is not shown once done", async () => {
    const world = backend("done");
    renderApp();
    expect(await screen.findByRole("navigation")).toBeInTheDocument();
    expect(called(world, "settings_get")).not.toHaveLength(0);
    expect(screen.queryByText("Fight the kipple.")).not.toBeInTheDocument();
  });

  it("can be skipped from any step, which saves it as done and opens Overview", async () => {
    const world = backend("permissions");
    renderApp();
    await heading("A word about permissions");
    fireEvent.click(button("Skip setup"));
    await waitFor(() => expect(screen.getByRole("navigation")).toBeInTheDocument());
    expect(world.step).toBe("done");
    expect(screen.getByRole("heading", { level: 1 })).toHaveTextContent("Overview");
  });

  it("resumes at the saved step, and saves every step it moves to", async () => {
    const world = backend("locations");
    renderApp();
    expect(await heading("Which folders should Kipple look after?")).toBeInTheDocument();
    expect(screen.getByText("Step 1 of 4")).toBeInTheDocument();
    fireEvent.click(button("Back"));
    expect(await heading("Fight the kipple.")).toBeInTheDocument();
    expect(world.step).toBe("welcome");
    fireEvent.click(button("Get started"));
    expect(await heading("Which folders should Kipple look after?")).toBeInTheDocument();
    expect(world.step).toBe("locations");
  });

  it("pre-checks the user folders that exist, shows the sync-root notice and adds what stays checked", async () => {
    const world = backend("locations");
    renderApp();
    const desktop = await screen.findByRole("checkbox", { name: "Desktop" });
    expect(desktop).toBeChecked();
    expect(screen.queryByRole("checkbox", { name: "Music" })).not.toBeInTheDocument();
    // Documents syncs to the cloud: the notice says what that means.
    expect(screen.getByText(/also change on your other devices/)).toBeInTheDocument();
    fireEvent.click(screen.getByRole("checkbox", { name: "Documents" }));
    expect(screen.queryByText(/also change on your other devices/)).not.toBeInTheDocument();
    fireEvent.click(desktop);
    fireEvent.click(button("Continue"));
    expect(await heading("A word about permissions")).toBeInTheDocument();
    expect(called(world, "locations_add_default").map((a) => a.folder)).toEqual(["downloads", "pictures", "videos"]);
    expect(world.step).toBe("permissions");
  });

  it("adds a folder through the native dialog and keeps the choice when resumed", async () => {
    const world = backend("locations", { locations: [location(1, "desktop", { enabled: false })] });
    renderApp();
    // An existing location shows as it is: the switched-off Desktop starts unchecked.
    expect(await screen.findByRole("checkbox", { name: "Desktop" })).not.toBeChecked();
    fireEvent.click(button("Add folder…"));
    expect(await screen.findByText("/Users/zoe/OneDrive/Work")).toBeInTheDocument();
    expect(screen.getByText(/also change on your other devices/)).toBeInTheDocument();
    expect(called(world, "locations_add_via_dialog")).toHaveLength(1);
  });

  it("can't continue with no folder at all", async () => {
    backend("locations");
    renderApp();
    await screen.findByRole("checkbox", { name: "Desktop" });
    for (const name of ["Desktop", "Downloads", "Documents", "Pictures", "Videos"]) {
      fireEvent.click(screen.getByRole("checkbox", { name }));
    }
    expect(button("Continue")).toBeDisabled();
  });

  it("shows the first scan's progress and moves on when it is done", async () => {
    const downloads = location(1, "downloads");
    const world = backend("scan", {
      locations: [downloads],
      scans: [{ location_id: 1, phase: "running", items: 1200, added: null, updated: null, removed: null, unreadable: null, failure: null }],
    });
    renderApp();
    expect(await heading("Kipple is taking a first look")).toBeInTheDocument();
    expect(await screen.findByText("Scanning downloads: 1,200 items so far")).toBeInTheDocument();
    expect(button("Continue")).toBeDisabled();
    await act(() =>
      emit("scan-progress", {
        scans: [{ location_id: 1, phase: "done", items: 3400, added: 3400, updated: 0, removed: 0, unreadable: 0, failure: null }],
      }),
    );
    expect(await heading("First look done")).toBeInTheDocument();
    fireEvent.click(button("Continue"));
    expect(await heading("Your first quick wins")).toBeInTheDocument();
    expect(world.step).toBe("quick_wins");
  });

  it("ends on the quick wins, which can open Cleanup", async () => {
    const world = backend("quick_wins", {
      locations: [location(1, "downloads")],
      scans: [{ location_id: 1, phase: "done", items: 3400, added: 3400, updated: 0, removed: 0, unreadable: 0, failure: null }],
    });
    renderApp();
    expect(await heading("Your first quick wins")).toBeInTheDocument();
    expect(await screen.findByText(/3,400 items in 1 folder/)).toBeInTheDocument();
    fireEvent.click(button("Review cleanup"));
    await waitFor(() => expect(screen.getByRole("navigation")).toBeInTheDocument());
    expect(screen.getByRole("heading", { level: 1 })).toHaveTextContent("Cleanup");
    expect(world.step).toBe("done");
  });

  it("lists the biggest quick wins, each opening Cleanup on its chip", async () => {
    const world = backend("quick_wins", {
      locations: [location(1, "downloads")],
      scans: [{ location_id: 1, phase: "done", items: 3400, added: 3400, updated: 0, removed: 0, unreadable: 0, failure: null }],
      summary: {
        detectors: [
          { detector: "duplicate", count: 40, reclaim_bytes: 2_100_000 },
          { detector: "installer_old", count: 12, reclaim_bytes: 1_900_000_000 },
          { detector: "empty_dir", count: 0, reclaim_bytes: 0 },
        ],
        count: 52,
        reclaim_bytes: 1_902_100_000,
      },
    });
    renderApp();
    const list = (await screen.findByRole("button", { name: /Old installers/ })).closest("ul")!;
    expect(within(list).getAllByRole("button").map((b) => b.textContent)).toEqual([
      "Old installers12 files · 1.9 GB",
      "Duplicates40 files · 2.1 MB",
    ]);
    expect(screen.queryByText(/still working out/)).toBeNull();
    fireEvent.click(within(list).getByRole("button", { name: /Duplicates/ }));
    await waitFor(() => expect(screen.getByRole("navigation")).toBeInTheDocument());
    expect(screen.getByRole("heading", { level: 1 })).toHaveTextContent("Cleanup");
    const chips = await screen.findByRole("group", { name: "Kinds of clutter" });
    expect(within(chips).getByRole("button", { name: /Duplicates/ })).toHaveAttribute("aria-pressed", "true");
    expect(world.step).toBe("done");
  });

  it("can be run again from Settings", async () => {
    const world = backend("done");
    renderApp();
    fireEvent.click(within(await screen.findByRole("navigation")).getByRole("button", { name: "Settings" }));
    fireEvent.click(await screen.findByRole("button", { name: "Run setup again" }));
    expect(await heading("Fight the kipple.")).toBeInTheDocument();
    expect(world.step).toBe("welcome");
  });
});

function renderGuide(os: "macos" | "windows" | "linux") {
  return render(
    <I18nProvider>
      <PermissionsGuide os={os} />
    </I18nProvider>,
  );
}

describe("Permissions guide", () => {
  afterEach(() => clearMocks());

  it("on macOS explains the folder prompts and offers Full Disk Access as optional", async () => {
    const world = backend("permissions");
    renderGuide("macos");
    expect(screen.getByText(/macOS asks once for each folder/)).toBeInTheDocument();
    expect(await screen.findByText("Not allowed")).toBeInTheDocument();
    fireEvent.click(button("Open Full Disk Access settings"));
    fireEvent.click(button("Open Files and Folders settings"));
    await waitFor(() =>
      expect(called(world, "permissions_open_settings").map((a) => a.pane)).toEqual(["full_disk_access", "files_and_folders"]),
    );
  });

  it("on Windows warns only when Controlled folder access may block Kipple", async () => {
    const world = backend("permissions");
    mockIPC((cmd, args: any) => {
      world.calls.push([cmd, args]);
      if (cmd === "get_locale") return "en-US";
      if (cmd === "permissions_status") return { full_disk_access: null, controlled_folder_access: true };
      return null;
    });
    renderGuide("windows");
    expect(await screen.findByText(/^Controlled folder access is on\./)).toBeInTheDocument();
    fireEvent.click(button("Open Windows Security"));
    await waitFor(() => expect(called(world, "permissions_open_settings").map((a) => a.pane)).toEqual(["controlled_folder_access"]));
  });

  it("on Linux says nothing is needed", async () => {
    backend("permissions");
    renderGuide("linux");
    expect(screen.getByText(/Kipple needs no extra permissions on Linux/)).toBeInTheDocument();
    expect(screen.queryByRole("button")).not.toBeInTheDocument();
  });
});
