// SPDX-License-Identifier: GPL-3.0-or-later
// The worlds the e2e tests start in. A test picks one with `openApp(page, "<name>")`.
import type { DefaultFolder } from "../../src/bindings";
import type { FileSeed, World } from "./world";

const MB = 1_000_000;

/** What the user's folders hold on disk. */
const DISK: Partial<Record<DefaultFolder, FileSeed[]>> = {
  downloads: [
    { name: "Zoom_6.2.1.dmg", size: 120 * MB, ageDays: 214 },
    { name: "invoice-2026-11.pdf", size: 240_000, ageDays: 20 },
    { name: "Setup_Office.exe", size: 4 * MB, placeholder: true, ageDays: 500 },
    // A second copy of Pictures/Holiday 1.jpg.
    { name: "Holiday 1 (1).jpg", size: 3 * MB, ageDays: 10, content: "holiday-1" },
  ],
  desktop: [
    { name: "Screenshot 2026-12-01 at 10.00.00.png", size: 2 * MB, ageDays: 200 },
    { name: "Screenshot 2026-12-02 at 16.30.12.png", size: 2 * MB, ageDays: 150 },
    { name: "notes.txt", size: 4_000 },
    { name: "budget.xlsx", size: 80_000 },
    { name: "report.pdf", size: 900_000 },
  ],
  pictures: [
    { name: "IMG_0001.jpg", size: 3 * MB },
    { name: "IMG_0002.jpg", size: 3 * MB },
    { name: "IMG_0003.jpg", size: 3 * MB },
    { name: "Holiday 1.jpg", size: 3 * MB, ageDays: 400, content: "holiday-1" },
  ],
};

function seed(world: World) {
  for (const [folder, files] of Object.entries(DISK)) world.disk.set(folder as DefaultFolder, files);
}

/** Onboarding done; Downloads, Desktop and Pictures are Locations and scanned. */
function home(world: World) {
  seed(world);
  world.settings.onboarding = "done";
  for (const folder of ["downloads", "desktop", "pictures"] as const) world.index(world.addLocation(folder).id);
}

export const SCENARIOS = {
  /** A first launch: onboarding from the welcome step, nothing added yet. */
  fresh(world: World) {
    seed(world);
    world.settings.onboarding = "welcome";
  },
  home,
  /** `home`, but Downloads is on a drive without a Trash (a USB stick on Windows, a share). */
  "no-trash"(world: World) {
    seed(world);
    world.settings.onboarding = "done";
    world.index(world.addLocation("downloads", { canTrash: false }).id);
  },
  /** `home`, with two finished batches in History: the Desktop's screenshots moved into a
   * folder (a tidy), then an installer trashed (a cleanup). */
  history(world: World) {
    home(world);
    const desktop = world.locations.find((l) => l.kind === "desktop")!;
    const shots = world.items.filter((i) => i.locationId === desktop.id && i.name.startsWith("Screenshot"));
    world.apply(
      world.plan("tidy", [
        { op: "create_dir", itemId: null, locationId: desktop.id, name: "Screenshots", newName: null, size: 0 },
        ...shots.map((i) => ({ op: "move" as const, itemId: i.id, locationId: desktop.id, name: i.name, newName: i.name, size: i.size, toDir: "Screenshots" })),
      ]).id,
    );
    const zoom = world.items.find((i) => i.name === "Zoom_6.2.1.dmg")!;
    world.apply(world.plan("cleanup", [{ op: "trash", itemId: zoom.id, locationId: zoom.locationId, name: zoom.name, newName: null, size: zoom.size }]).id);
  },
  /** `home`, then a "Sort by type" on the Desktop that a crash stopped after 3 of its steps. */
  interrupted(world: World) {
    home(world);
    const desktop = world.locations.find((l) => l.kind === "desktop")!;
    const desktopFiles = world.items.filter((i) => i.locationId === desktop.id);
    const ops = ["Screenshots", "Spreadsheets"].flatMap((folder) => [
      { op: "create_dir" as const, itemId: null, locationId: desktop.id, name: folder, newName: null, size: 0 },
      ...desktopFiles
        .filter((i) => (folder === "Screenshots" ? i.name.startsWith("Screenshot") : i.name.endsWith(".xlsx")))
        .map((i) => ({ op: "move" as const, itemId: i.id, locationId: desktop.id, name: i.name, newName: i.name, size: i.size, toDir: folder })),
    ]);
    world.apply(world.plan("tidy", ops).id, { stopAfter: 3 });
  },
} satisfies Record<string, (world: World) => void>;

export type ScenarioName = keyof typeof SCENARIOS;
