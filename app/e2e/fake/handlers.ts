// SPDX-License-Identifier: GPL-3.0-or-later
// One handler per command of the generated bindings, typed from them: a command added, removed or
// changed in Rust (and regenerated) breaks `tsc -p e2e` here until the fake follows.
import {
  type CategoryFolder,
  commands,
  type Coded,
  type DefaultFolder,
  events,
  type ItemView,
  type RenamePreview,
  type RenameRowView,
  type StepView,
  type StorageAtInput,
  type StorageEntryView,
  type StorageLevelView,
  type TidyFolderView,
} from "../../src/bindings";
import { candidates, DETECTORS, groups, groupView } from "./cleanup";
import { categoryOf, coded, type Item, type Op, World } from "./world";

type Commands = typeof commands;
export type CommandName = keyof Commands;
/** What a command answers when it succeeds: the `data` of a `typedError` result, or the value. */
type Ok<R> = R extends { status: "ok"; data: infer D } ? D : R extends { status: "error" } ? never : R;
export type Answer<K extends CommandName> = Ok<Awaited<ReturnType<Commands[K]>>>;
/** Every command, with the bindings' parameters. Throw {@link coded} for an error answer. */
export type Handlers = { [K in CommandName]: (...args: Parameters<Commands[K]>) => Answer<K> | Promise<Answer<K>> };

const DEFAULT_FOLDERS: DefaultFolder[] = ["desktop", "downloads", "documents", "pictures", "music", "videos"];

export function makeHandlers(world: World): Handlers {
  /** The backend runs the detectors after every scan and rescan; the lists refetch on "done". */
  function detected() {
    void events.detectorsFinished.emit({ outcome: "done", failure: null });
    void events.detectorsProgress.emit({ phase: "idle", done: null, total: null });
  }

  /** A scan: progress ticks, then the index holds what is on disk (DESIGN.md §10 first scan). */
  function startScan(locationId: number) {
    const total = (world.disk.get(world.location(locationId).kind as DefaultFolder) ?? []).length;
    let tick = 0;
    const step = () => {
      tick++;
      if (tick < world.scanTicks) {
        world.scans.set(locationId, world.scanView(locationId, "running", Math.floor((total * tick) / world.scanTicks)));
        void events.scanProgress.emit({ scans: [...world.scans.values()] });
        setTimeout(step, world.scanTickMs);
        return;
      }
      world.finishScan(() => {
        world.index(locationId);
        void events.scanProgress.emit({ scans: [...world.scans.values()] });
        void events.indexChanged.emit({ location_ids: [locationId] });
        detected();
      });
    };
    world.scans.set(locationId, world.scanView(locationId, "queued", 0));
    void events.scanProgress.emit({ scans: [...world.scans.values()] });
    setTimeout(step, world.scanTickMs);
  }

  /** After a batch the backend scans the Locations it touched again: Browse refetches. */
  function rescan<T extends { batch_id: number | null } | { report: { batch_id: number | null } }>(result: T): T {
    const id = "report" in result ? result.report.batch_id : result.batch_id;
    if (id !== null) void events.indexChanged.emit({ location_ids: world.touched(id) });
    detected();
    return result;
  }

  function applyPlan(planId: string, resolution: string | null, deletePermanently: number | null, insteadOfTrash = false) {
    const { report } = world.apply(planId, { resolution, deletePermanently, insteadOfTrash });
    void events.batchProgress.emit({
      batch_id: report.batch_id,
      ops_done: report.ops_total,
      ops_total: report.ops_total,
      bytes_done: report.bytes_done,
      bytes_total: report.bytes_done,
      finished: true,
    });
    return rescan(report);
  }

  return {
    appInfo: () => ({ version: "0.1.0-e2e", os: world.os }),
    getLocale: () => "en-US",
    settingsGet: () => world.settings,
    settingsSet: (patch) => {
      for (const [key, value] of Object.entries(patch)) if (value !== null) Object.assign(world.settings, { [key]: value });
      return { ...world.settings };
    },
    configExport: () => false,
    configImport: () => null,
    dataRemoveAll: () => null,
    diagnosticsExport: () => false,
    getAppearance: () => ({ preference: "system", effective: "light" }),
    setThemePreference: (preference) => ({ preference, effective: preference === "dark" ? "dark" : "light" }),

    locationsList: () => world.locations,
    locationsDefaults: () =>
      DEFAULT_FOLDERS.map((folder) => ({ folder, available: true, in_sync_root: false })),
    locationsAddDefault: (folder) => {
      const location = world.addLocation(folder);
      startScan(location.id);
      return location;
    },
    // The OS folder dialog: cancelled.
    locationsAddViaDialog: () => null,
    locationsRemove: (id) => {
      world.locations = world.locations.filter((l) => l.id !== id);
      world.items = world.items.filter((i) => i.locationId !== id);
      world.scans.delete(id);
      return null;
    },
    locationsSetEnabled: (id, enabled) => {
      const location = world.location(id);
      location.enabled = enabled;
      return location;
    },

    scanStart: (locationId) => {
      for (const l of world.locations) if (l.enabled && (locationId === null || l.id === locationId)) startScan(l.id);
      return null;
    },
    scanPause: () => {},
    scanResume: () => {},
    scanCancel: () => {},
    scanStatus: () => [...world.scans.values()],

    itemsQuery: (filter, sort, page) => query(world, world.items, filter, sort, page),
    itemsSearch: (text, filter, sort, page) =>
      query(world, world.items.filter((i) => i.name.toLowerCase().includes(text.toLowerCase())), filter, sort, page),
    itemsGet: (id) => {
      const item = world.item(id);
      if (!item) throw coded("item_not_found");
      const none = { ext: null, mime: null, last_used_source: null, origin_url: null, width: null, height: null };
      return { item: world.itemView(item), ...none, taken_at: null, camera_make: null, camera_model: null, pages: null, duration_seconds: null };
    },
    itemsCacheMeta: () => null,
    previewOpen: () => {
      throw coded("preview_unsupported");
    },
    previewThumbnail: () => null,
    itemsOpen: () => ({ opened: true, confirm: null }),
    itemsReveal: () => null,

    renamePreview: (itemIds, steps) => renamePreview(world, itemIds, steps),
    plansRename: (itemIds, steps) => {
      const preview = renamePreview(world, itemIds, steps);
      const ops = preview.rows
        .filter((row) => row.changed && row.issues.length === 0)
        .map((row): Omit<Op, "index"> => {
          const item = world.item(row.item_id)!;
          return { op: "rename", itemId: item.id, locationId: item.locationId, name: row.old_name, newName: row.new_name, size: item.size };
        });
      return world.plan("rename", ops);
    },
    plansTrash: (itemIds) => {
      const items = itemIds.map((id) => world.item(id));
      const skipped = itemIds.filter((_, n) => !items[n]).map((item_id) => ({ item_id, code: "item_not_found" }));
      const ops = items
        .filter((i) => i !== undefined)
        .map((i): Omit<Op, "index"> => ({ op: "trash", itemId: i.id, locationId: i.locationId, name: i.name, newName: null, size: i.size }));
      return world.plan("cleanup", ops, skipped);
    },
    plansGet: (planId) => world.openPlan(planId).view,
    plansDiscard: (planId) => {
      world.plans.delete(planId);
      return null;
    },
    plansApply: (planId, resolutions, consent) =>
      applyPlan(planId, resolutions.find((r) => r.operation === null)?.resolution ?? null, consent?.delete_permanently ?? null, consent?.instead_of_trash),

    renamePresetsList: () => [],
    renamePresetsSave: (name, steps) => ({ id: name, builtin: false, name, steps }),
    renamePresetsDelete: () => null,

    plansRetry: (batchId) => {
      const retryable = new Set(["conflict", "locked_by_process", "disk_full"]);
      const ops = world
        .batch(batchId)
        .entries.filter((e) => ["skipped", "failed"].includes(e.view.status) && retryable.has(e.view.error_code ?? ""))
        .map(({ op }) => ({ ...op }));
      return world.plan(world.batch(batchId).view.source, ops);
    },
    plansMove: (itemIds, destination) => {
      if (destination.kind === "token") throw coded("destination_unknown");
      const folder = destination.kind === "item" ? world.item(destination.id) : undefined;
      if (destination.kind === "item" && folder?.kind !== "dir") throw coded("destination_not_folder");
      const locationId = folder ? folder.locationId : destination.id;
      const toDir = folder ? folder.name : "";
      const skipped: { item_id: number; code: string }[] = [];
      const ops: Omit<Op, "index">[] = [];
      for (const id of itemIds) {
        const item = world.item(id);
        if (!item) skipped.push({ item_id: id, code: "item_not_found" });
        else if (item.locationId === locationId && item.dir === toDir) skipped.push({ item_id: id, code: "already_there" });
        else if (item.id === folder?.id) skipped.push({ item_id: id, code: "move_into_itself" });
        else ops.push({ op: "move", itemId: id, locationId, name: item.name, newName: item.name, size: item.size, toDir });
      }
      return world.plan("move", ops, skipped);
    },
    destinationsPick: () => null,
    batchesSkipped: (batchId) => {
      const groups = new Map<string, { code: string; retryable: boolean; entries: { operation: number; op: string; status: string; name: string }[] }>();
      for (const { view } of world.batch(batchId).entries) {
        if (!view.error_code) continue;
        const group = groups.get(view.error_code) ?? { code: view.error_code, retryable: view.error_code === "conflict", entries: [] };
        group.entries.push({ operation: view.operation, op: view.op, status: view.status, name: view.name });
        groups.set(view.error_code, group);
      }
      return [...groups.values()];
    },
    plansTidy: (locationId, preset, folders) => tidy(world, locationId, preset, folders),

    permissionsStatus: () => ({ full_disk_access: true, controlled_folder_access: null }),
    permissionsOpenSettings: () => null,

    historyList: (before, sources, limit) => {
      const all = world.batches
        .map((b) => b.view)
        .filter((b) => b.status !== "running" && (sources.length === 0 || sources.includes(b.source)))
        .filter((b) => before === null || (b.id ?? 0) < before)
        .reverse();
      const batches = all.slice(0, limit);
      return { batches, next: all.length > limit ? (batches.at(-1)?.id ?? null) : null };
    },
    historyEntries: (batchId) => world.entries(batchId),
    historyUndo: (batchId, operations) => rescan(world.undo(batchId, operations)),
    recoveryList: () => world.batches.filter((b) => b.view.status === "interrupted").map((b) => b.view),
    recoveryResume: (batchId) => rescan(world.resume(batchId)),
    recoveryRollback: (batchId) => rescan(world.undo(batchId, null, true)),

    candidatesSummary: () => {
      const all = candidates(world).filter((c) => !c.item.offline);
      const bytes = (list: typeof all) => list.reduce((sum, c) => sum + (c.reclaim_bytes ?? 0), 0);
      // An Item in two detectors counts once in the total.
      const unique = [...new Map(all.map((c) => [c.item.id, c])).values()];
      return {
        detectors: DETECTORS.map((detector) => {
          const of = all.filter((c) => c.detector === detector);
          return { detector, count: of.length, reclaim_bytes: bytes(of) };
        }),
        count: unique.length,
        reclaim_bytes: bytes(unique),
      };
    },
    candidatesQuery: (detector, cursor, limit) => {
      const sorted = candidates(world)
        .filter((c) => detector === null || c.detector === detector)
        .sort((a, b) => (b.reclaim_bytes ?? 0) - (a.reclaim_bytes ?? 0) || a.item.id - b.item.id);
      const start = cursor ? sorted.findIndex((c) => c.item.id === cursor.item_id && c.reclaim_bytes === cursor.reclaim_bytes) + 1 : 0;
      const page = sorted.slice(start, start + (limit ?? 100));
      const last = page.at(-1);
      const more = start + page.length < sorted.length;
      return { candidates: page, next: more && last ? { reclaim_bytes: last.reclaim_bytes, item_id: last.item.id } : null };
    },
    duplicatesGroups: (after, limit) => {
      const all = groups(world).filter((g) => after === null || g.id > after);
      const page = all.slice(0, limit ?? 30);
      return { groups: page.map((g) => groupView(world, g)), next: all.length > page.length ? (page.at(-1)?.id ?? null) : null };
    },
    duplicatesGroup: (id) => {
      const group = groups(world).find((g) => g.id === id);
      if (!group) throw coded("group_not_found");
      return groupView(world, group);
    },
    duplicatesKeep: (groupId, itemId) => {
      const group = groups(world).find((g) => g.id === groupId);
      if (!group) throw coded("group_not_found");
      if (!group.copies.some((c) => c.id === itemId)) throw coded("item_not_in_group");
      world.keep.set(group.content, itemId);
      world.marks.push({ id: world.nextMarkId(), kind: "pinned", scope: "file", itemId, detector: null });
      return groupView(world, groups(world).find((g) => g.id === groupId)!);
    },
    marksSet: (kind, target) => {
      const id = world.nextMarkId();
      world.marks.push(
        target.scope === "detector"
          ? { id, kind, scope: "detector", itemId: null, detector: target.detector }
          : { id, kind, scope: target.scope, itemId: target.item_id, detector: null },
      );
      detected();
      return id;
    },
    marksClear: (id) => {
      const before = world.marks.length;
      world.marks = world.marks.filter((m) => m.id !== id);
      detected();
      return world.marks.length < before;
    },
    marksList: () =>
      world.marks.map((m) => ({
        id: m.id,
        kind: m.kind,
        scope: m.scope,
        path: m.itemId === null ? null : (world.item(m.itemId) && world.itemView(world.item(m.itemId)!).path) ?? null,
        detector: m.detector,
        created: Date.now(),
      })),
    detectorsStatus: () => ({ phase: "idle", done: null, total: null }),

    // K-5.9, roughly as `stat_daily` counts: done trash, rename and move steps, minus what an
    // Undo put back; everything on today.
    statsSummary: () => {
      let bytes = 0;
      let files = 0;
      for (const batch of world.batches) {
        const sign = batch.view.source === "undo" ? -1 : 1;
        for (const { view, op } of batch.entries) {
          if (view.status !== "done" || op.op === "create_dir") continue;
          files += sign;
          if (op.op === "trash") bytes += sign * op.size;
        }
      }
      const now = new Date();
      const day = `${now.getFullYear()}-${String(now.getMonth() + 1).padStart(2, "0")}-${String(now.getDate()).padStart(2, "0")}`;
      const counted = files !== 0 || bytes !== 0;
      return {
        bytes_reclaimed: Math.max(0, bytes),
        files_tidied: Math.max(0, files),
        since: counted ? day : null,
        days: counted ? [{ day, bytes_reclaimed: bytes, files_tidied: Math.max(0, files) }] : [],
      };
    },
    scannedTotals: () => {
      const files = world.items.filter((i) => {
        const location = world.location(i.locationId);
        return i.kind === "file" && location.enabled && location.online;
      });
      return { files: files.length, bytes: files.reduce((sum, i) => sum + i.size, 0) };
    },
    storageLevel: (at) => storageLevel(world, at),
    storageBiggest: (at) => {
      storageLevel(world, at);
      return world.items
        .filter((i) => i.kind === "file" && !i.placeholder && i.size > 0 && (at.kind !== "location" || i.locationId === at.id))
        .sort((a, b) => b.size - a.size)
        .map((i) => ({
          folder: i.dir.split("/").at(-1) || "Home",
          entry: { location_id: i.locationId, item_id: i.id, name: i.name, kind: "file", category: categoryOf(i), bytes: i.size, files: 1 },
        }));
    },
    storageDisks: () => {
      const shown = world.locations.filter((l) => l.enabled && l.online);
      return shown.length ? [{ location_ids: shown.map((l) => l.id), total: 500_000_000_000, free: 120_000_000_000 }] : [];
    },
    containersLook: () => ({
      engines: [
        {
          id: "engine",
          name: "Colima",
          build_cache: world.containersCleaned ? 0 : 37_700_000_000,
          unnamed_images: world.containersCleaned ? { count: 0, bytes: 0 } : { count: 134, bytes: 3_500_000_000 },
          cache_volumes: world.containersCleaned ? [] : [{ name: "shop-gocache", bytes: 2_000_000_000 }],
          build_volumes: [{ name: "shop-target", bytes: 5_000_000_000 }],
          other_volumes: { count: 50, bytes: 3_400_000_000 },
          unused_images: { count: 88, bytes: 17_700_000_000 },
        },
      ],
      stopped: ["Docker Desktop"],
    }),
    containersClean: () => {
      world.containersCleaned = true;
      return { bytes: 43_200_000_000, incomplete: false };
    },
    spaceDisk: () => ({
      measured_at: Date.now(),
      used: 440_000_000_000,
      total: 500_000_000_000,
      parts: [
        { key: "containers:Colima", name: "Colima", kind: "containers", bytes: 132_000_000_000 },
        { key: "apps:", name: "", kind: "apps", bytes: 44_000_000_000 },
        { key: "hidden:.superset", name: ".superset", kind: "hidden", bytes: 37_000_000_000 },
      ],
      smaller: 9_000_000_000,
      unseen: 218_000_000_000,
    }),
    spaceDiskReveal: () => null,
    spaceOverview: () => ({
      caches: [
        { id: "jetbrains", name: "JetBrains IDEs", effect: "rebuilt", bytes: 7_200_000_000, in_use: false },
        { id: "chrome", name: "Google Chrome", effect: "downloaded", bytes: 900_000_000, in_use: true },
        { id: "npm", name: "npm", effect: "downloaded", bytes: 17_000_000_000, in_use: false },
        { id: "docker", name: "Docker", effect: "own_tool", bytes: 34_000_000_000, in_use: false },
      ].filter((c) => !world.cleanedCaches.has(c.id)),
      other: [{ name: "com.example.player", bytes: 650_000_000 }],
      other_rest: 40_000_000,
      since: { since: Date.now() - 7 * 86_400_000, used: 12_000_000_000, changes: [{ location_id: null, name: "Docker", bytes: 11_000_000_000 }] },
    }),
    spaceOutlook: () => ({
      total: 500_000_000_000,
      free: 60_000_000_000,
      forecast: { kind: "full", days: 41 },
      grew: { location_id: null, name: "Docker", bytes: 11_000_000_000 },
      since: Date.now() - 7 * 86_400_000,
      ready: [
        { id: "npm", name: "npm", effect: "downloaded", bytes: 17_000_000_000, in_use: false },
        { id: "jetbrains", name: "JetBrains IDEs", effect: "rebuilt", bytes: 7_000_000_000, in_use: false },
      ].filter((c) => !world.cleanedCaches.has(c.id)),
    }),
    plansCaches: (ids) =>
      world.plan(
        "cleanup",
        ids.map((id): Omit<Op, "index"> => ({ op: "trash", cache: id, itemId: null, locationId: -1, name: `${id}: cache`, newName: null, size: 0 })),
        [],
      ),
    appsList: () => [
      { id: "game", name: "Old Game", version: "2.1", bytes: null, measurable: true, last_used: Date.now() - 400 * 86_400_000, can_reveal: true },
      { id: "video", name: "Video Studio", version: "11.0", bytes: null, measurable: true, last_used: Date.now() - 86_400_000, can_reveal: true },
      { id: "notes", name: "Notes", version: null, bytes: 48_000_000, measurable: false, last_used: null, can_reveal: false },
    ],
    appsSizes: () => [
      { id: "game", bytes: 3_400_000_000 },
      { id: "video", bytes: 6_200_000_000 },
    ],
    appsActivity: () => ({
      memory_total: 16_000_000_000,
      memory_used: 15_000_000_000,
      cpu: 34,
      apps: [
        { name: "Browser", memory: 4_200_000_000, cpu: 6, processes: 23, closable: true },
        { name: "Video Studio", memory: 2_100_000_000, cpu: 21, processes: 3, closable: true },
        { name: "Desktop", memory: 900_000_000, cpu: 2, processes: 1, closable: false },
      ].filter((a) => !world.closedApps.has(a.name)),
    }),
    // Video Studio asks about unsaved work, so it only goes by force.
    appsClose: (name, force) => {
      if (name === "Video Studio" && !force) return false;
      world.closedApps.add(name);
      return true;
    },
    appsStartup: () => [
      { id: "sync", name: "Cloud Sync", enabled: true, everyone: false },
      { id: "updater", name: "Updater", enabled: false, everyone: true },
    ],
    appsReveal: () => null,
    appsOpenSettings: () => null,
    trashOpen: () => null,
    trashUsage: () => ({ bytes: world.trash.reduce((sum, i) => sum + i.size, 0), items: world.trash.length, only_kipple: false }),
    detectorsRun: () => {
      void events.detectorsProgress.emit({ phase: "detecting", done: 0, total: DETECTORS.length });
      setTimeout(detected, world.scanTickMs);
    },
  };
}

/** The storage map's levels, added up like the backend does. */
function storageLevel(world: World, at: StorageAtInput): StorageLevelView {
  const shown = (id: number) => world.locations.some((l) => l.id === id && l.enabled && l.online);
  const folder = at.kind === "item" ? world.items.find((i) => i.id === at.id && i.kind === "dir") : undefined;
  const locationId = at.kind === "location" ? at.id : folder?.locationId;
  if (at.kind !== "all" && (locationId === undefined || !shown(locationId))) throw coded("storage_not_found");
  const dir = folder ? [folder.dir, folder.name].filter(Boolean).join("/") : "";
  const inside = (i: Item) => locationId === undefined || (i.locationId === locationId && (!dir || i.dir === dir || i.dir.startsWith(`${dir}/`)));
  const files = world.items.filter((i) => i.kind !== "dir" && shown(i.locationId) && inside(i));
  const entries = new Map<string, StorageEntryView>();
  const types = new Map<string, { category: string; bytes: number; files: number }>();
  for (const i of files) {
    const size = i.placeholder ? 0 : i.size;
    const below = dir ? i.dir.slice(dir.length + 1) : i.dir;
    const name = locationId === undefined ? "" : below.split("/")[0] || i.name;
    const key = locationId === undefined ? String(i.locationId) : name;
    let entry = entries.get(key);
    if (!entry) {
      const own = locationId === undefined ? undefined : world.items.find((o) => o.locationId === locationId && o.dir === dir && o.name === name);
      const kind = locationId === undefined || below ? "dir" : i.kind;
      entry = { location_id: i.locationId, item_id: own?.id ?? null, name, kind, category: kind === "dir" ? "other" : categoryOf(i), bytes: 0, files: 0 };
      entries.set(key, entry);
    }
    entry.bytes! += size;
    entry.files! += 1;
    const type = types.get(categoryOf(i)) ?? { category: categoryOf(i), bytes: 0, files: 0 };
    type.bytes += size;
    type.files += 1;
    types.set(type.category, type);
  }
  const ranked = [...entries.values()].sort((a, b) => b.bytes! - a.bytes!);
  const big = ranked.filter((e) => e.bytes! > 0);
  return {
    bytes: ranked.reduce((sum, e) => sum + e.bytes!, 0),
    files: files.length,
    entries: big,
    rest: ranked.length - big.length,
    rest_bytes: 0,
    categories: [...types.values()].filter((t) => t.bytes > 0).sort((a, b) => b.bytes - a.bytes),
  };
}

function query(
  world: World,
  items: Item[],
  filter: Parameters<Commands["itemsQuery"]>[0],
  sort: Parameters<Commands["itemsQuery"]>[1],
  page: Parameters<Commands["itemsQuery"]>[2],
) {
  const statuses = filter.statuses ?? [];
  // As in the index: what is directly in the folder.
  const folder = filter.folder == null ? undefined : world.item(filter.folder);
  const inside = folder && [folder.dir, folder.name].filter(Boolean).join("/");
  let views: ItemView[] = items
    .filter((i) => filter.folder == null || (i.locationId === folder?.locationId && i.dir === inside))
    .map((i) => world.itemView(i))
    .filter((v) => !filter.locations?.length || filter.locations.includes(v.location_id))
    .filter((v) => !filter.categories?.length || filter.categories.includes(v.category))
    .filter((v) => !v.is_hidden || statuses.includes("hidden"));
  const key = (v: ItemView): string | number =>
    sort.field === "name" ? v.name.toLowerCase() : sort.field === "size" ? (v.size ?? 0) : sort.field === "modified" ? (v.modified ?? 0) : (v.last_used ?? 0);
  views = views.sort((a, b) => (key(a) < key(b) ? -1 : key(a) > key(b) ? 1 : 0) * (sort.descending ? -1 : 1));
  const start = Number(page.cursor ?? 0);
  const limit = page.limit ?? 200;
  const next = start + limit < views.length ? String(start + limit) : null;
  return { items: views.slice(start, start + limit), next };
}

// —— Rename ——————————————————————————————————————————————————————————————

function split(name: string): [string, string] {
  const dot = name.lastIndexOf(".");
  return dot > 0 ? [name.slice(0, dot), name.slice(dot)] : [name, ""];
}

/** The steps the flows use, like `kipple_core::rename` (stem scope unless the step says so). */
function rename(name: string, steps: StepView[], index: number): string {
  for (const step of steps) {
    const [stem, ext] = split(name);
    const scoped = (fn: (s: string) => string, scope: string = "stem") =>
      scope === "name" ? fn(name) : scope === "extension" ? stem + "." + fn(ext.slice(1)) : fn(stem) + ext;
    switch (step.type) {
      case "replace": {
        const flags = step.match_case ? "g" : "gi";
        const find = step.regex ? new RegExp(step.find, flags) : new RegExp(step.find.replace(/[.*+?^${}()|[\]\\]/g, "\\$&"), flags);
        if (step.find) name = scoped((s) => s.replace(find, step.with), step.scope);
        break;
      }
      case "set":
        name = scoped(() => step.text, step.scope);
        break;
      case "remove":
        name = scoped((s) => [...s].filter((c) => !step.chars.includes(c)).join(""), step.scope);
        break;
      case "prefix":
        name = step.text + name;
        break;
      case "suffix":
        name = stem + step.text + ext;
        break;
      case "sequence": {
        const n = String(step.start + index * step.by).padStart(step.digits, "0");
        name = step.position === "start" ? n + step.separator + name : stem + step.separator + n + ext;
        break;
      }
      case "case": {
        const fns: Record<string, (s: string) => string> = {
          lower: (s) => s.toLowerCase(),
          upper: (s) => s.toUpperCase(),
          title: (s) => s.replace(/\b\w/g, (c) => c.toUpperCase()),
          kebab: (s) => s.toLowerCase().replace(/[\s_]+/g, "-"),
          snake: (s) => s.toLowerCase().replace(/[\s-]+/g, "_"),
        };
        name = scoped(fns[step.style]!, step.scope);
        break;
      }
      case "trim":
        name = stem.trim() + ext;
        break;
      case "extension":
        name = stem + (step.to ? `.${step.to.replace(/^\./, "")}` : "");
        break;
      default:
        break;
    }
  }
  return name;
}

function renamePreview(world: World, itemIds: number[], steps: StepView[]): RenamePreview {
  const items = itemIds.map((id) => world.item(id)).filter((i) => i !== undefined);
  const rows: RenameRowView[] = items.map((item, index) => {
    const new_name = rename(item.name, steps, index);
    return { item_id: item.id, old_name: item.name, new_name, changed: new_name !== item.name, case_only: false, issues: [] };
  });
  const after = new Map(rows.map((r) => [r.item_id, r.new_name]));
  for (const row of rows) {
    if (!row.changed) continue;
    const item = world.item(row.item_id)!;
    const issues: Coded[] = [];
    if (row.new_name.includes("/")) issues.push(coded("illegal_char", { char: "/" }));
    if (rows.some((r) => r !== row && r.new_name === row.new_name)) issues.push(coded("duplicate_in_batch"));
    // A file in the folder keeps the name, unless it is renamed away in this batch.
    else if (world.siblings(item).some((s) => s.id !== item.id && (after.get(s.id) ?? s.name) === row.new_name)) {
      issues.push(coded("exists_in_folder"));
    }
    row.issues = issues;
  }
  const changed = rows.filter((r) => r.changed);
  return {
    rows,
    step_errors: [],
    apply_count: changed.filter((r) => r.issues.length === 0).length,
    skip_count: changed.filter((r) => r.issues.length > 0).length,
  };
}

// —— Tidy ————————————————————————————————————————————————————————————————

/** "Sort by type" (the one preset the fake plans): every file in the Location's root into the
 * folder of its type category, named in the UI's language. */
function tidy(world: World, locationId: number, preset: string, folders: CategoryFolder[]) {
  if (preset !== "sort_by_type") throw coded("tidy_preset_unknown");
  const names = new Map(folders.map((f) => [f.category, f.name]));
  const root = world.items.filter((i) => i.locationId === locationId && i.dir === "");
  const skipped = new Map<string, string[]>();
  const skip = (code: string, name: string) => skipped.set(code, [...(skipped.get(code) ?? []), name]);
  const moves = new Map<string, Item[]>();
  for (const item of root) {
    if (item.kind !== "file") skip("not_a_file", item.name);
    else if (item.placeholder) skip("placeholder", item.name);
    else {
      const folder = names.get(categoryOf(item)) ?? names.get("other") ?? "Other";
      moves.set(folder, [...(moves.get(folder) ?? []), item]);
    }
  }
  const ops: Omit<Op, "index">[] = [];
  const views: TidyFolderView[] = [];
  for (const [folder, items] of moves) {
    const exists = root.some((i) => i.kind === "dir" && i.name === folder);
    if (!exists) ops.push({ op: "create_dir", itemId: null, locationId, name: folder, newName: null, size: 0 });
    for (const item of items) ops.push({ op: "move", itemId: item.id, locationId, name: item.name, newName: item.name, size: item.size, toDir: folder });
    views.push({ depth: 0, name: folder, is_new: !exists, total: items.length, files: items.slice(0, 20).map((i) => i.name), files_more: Math.max(0, items.length - 20) });
  }
  const moved = [...moves.values()].flat().length;
  return {
    plan: moved > 0 ? world.plan("tidy", ops) : null,
    folders: views,
    moves: moved,
    skipped: [...skipped].map(([code, list]) => ({ code, count: list.length, names: list.slice(0, 20) })),
  };
}

/** `history_undo` → `historyUndo`: how the bindings name a command. */
export const camel = (command: string) => command.replace(/_([a-z0-9])/g, (_, c: string) => c.toUpperCase());

export const COMMAND_NAMES = Object.keys(commands) as CommandName[];
