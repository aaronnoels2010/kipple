// SPDX-License-Identifier: GPL-3.0-or-later
// The in-memory world behind the e2e fake (K-8.7): Locations, the files on "disk", the index, plans,
// batches and the Trash. It behaves like the backend where the flows under test look: a plan is a
// dry run, apply changes the world and journals a batch, Undo puts files back, a rollback ends an
// interrupted batch. Names only cross to the UI, like the real IPC (ADR-0007).
import type {
  BatchReportView,
  Coded,
  DefaultFolder,
  HistoryBatch,
  HistoryEntry,
  IssueView,
  ItemView,
  LocationView,
  OperationView,
  PlanView,
  ScanView,
  SettingsView,
  SkippedItem,
  UndoReportView,
  UndoSkipView,
} from "../../src/bindings";

/** Found in the e2e bundle, and must never be in the production one (e2e/check-bundle.mjs). */
export const FAKE_MARKER = "kipple-e2e-fake";

export const HOME = "/home/sam";

/** A file as a scenario writes it. */
export interface FileSeed {
  name: string;
  size?: number;
  /** A folder inside the Location ("" = its root). */
  dir?: string;
  kind?: "file" | "dir";
  placeholder?: boolean;
  /** Days since it was last changed (30 if not given). */
  ageDays?: number;
  /** Files with the same tag have the same content: duplicates. */
  content?: string;
}

export interface Item {
  id: number;
  locationId: number;
  dir: string;
  name: string;
  kind: string;
  size: number;
  modified: number;
  placeholder: boolean;
  content?: string;
}

/** A "Keep this" or "Never suggest this again" (K-5.7). */
export interface Mark {
  id: number;
  kind: "pinned" | "never_suggest";
  scope: "file" | "folder" | "detector";
  itemId: number | null;
  detector: string | null;
}

export interface Op {
  /** A known cache, not an Item. */
  cache?: string;
  index: number;
  op: "trash" | "rename" | "move" | "create_dir";
  /** What it acts on; for `create_dir`, set when the folder is made. */
  itemId: number | null;
  locationId: number;
  name: string;
  newName: string | null;
  size: number;
  /** For a move: where to. */
  toDir?: string;
}

interface Plan {
  view: PlanView;
  ops: Op[];
}

interface Entry {
  view: HistoryEntry;
  op: Op;
  /** The item as it was before the step: what Undo puts back. */
  before: Item | null;
  /** Deleted for good: Undo can't bring it back. */
  permanent?: boolean;
}

interface Batch {
  view: HistoryBatch;
  entries: Entry[];
}

/** A failure the bindings turn into `{ status: "error", error }`: a plain object, not an Error. */
export const coded = (code: string, params: Coded["params"] = {}): Coded => ({ code, params });

const CATEGORIES: [RegExp, string][] = [
  [/\.(jpe?g|png|heic|gif|webp)$/i, "images"],
  [/\.pdf$/i, "pdfs"],
  [/\.(dmg|pkg|exe|msi|deb|appimage)$/i, "installers"],
  [/\.(zip|tar|gz|7z|rar)$/i, "archives"],
  [/\.(docx?|txt|md|odt|rtf)$/i, "documents"],
  [/\.(xlsx?|csv|ods)$/i, "spreadsheets"],
  [/\.(mp4|mov|mkv)$/i, "videos"],
  [/\.(mp3|flac|wav|m4a)$/i, "audio"],
];

export function categoryOf(item: { name: string; kind: string }): string {
  if (item.kind === "dir") return "folders";
  if (/^screenshot/i.test(item.name)) return "screenshots";
  return CATEGORIES.find(([re]) => re.test(item.name))?.[1] ?? "other";
}

const FOLDER_NAMES: Record<DefaultFolder, string> = {
  desktop: "Desktop",
  downloads: "Downloads",
  documents: "Documents",
  pictures: "Pictures",
  music: "Music",
  videos: "Videos",
};

const DAY = 24 * 60 * 60 * 1000;

export class World {
  settings: SettingsView = {
    language: "en",
    launch_at_login: false,
    keep_in_tray: false,
    keep_clean: false,
    clean_limit_gb: 20,
    update_check: true,
    thresholds: {},
    portable: false,
    onboarding: "welcome",
    keep_rule: "in_documents",
  };
  os: "macos" | "windows" | "linux" = "macos";
  locations: LocationView[] = [];
  /** What each default folder holds on disk: a Location's scan indexes it. */
  disk = new Map<DefaultFolder, FileSeed[]>();
  items: Item[] = [];
  trash: Item[] = [];
  scans = new Map<number, ScanView>();
  plans = new Map<string, Plan>();
  batches: Batch[] = [];
  marks: Mark[] = [];
  /** Known caches that were cleaned up, by ID. */
  cleanedCaches = new Set<string>();
  containersCleaned = false;
  /** Apps that Kipple closed. */
  closedApps = new Set<string>();
  /** The copy each group of duplicates keeps, by content tag, when the user chose one. */
  keep = new Map<string, number>();
  /** How long a scan takes, in ticks of `scanTickMs`. */
  scanTicks = 3;
  scanTickMs = 150;
  /** Scans stop just before the end until {@link releaseScans} (a test that watches progress). */
  holdScans = false;
  private held: (() => void)[] = [];
  private ids = { item: 1, location: 1, plan: 1, batch: 1, entry: 1, mark: 1 };

  nextMarkId(): number {
    return this.ids.mark++;
  }

  // —— Locations and scans ————————————————————————————————————————————

  addLocation(folder: DefaultFolder, opts: { canTrash?: boolean } = {}): LocationView {
    const location: LocationView = {
      id: this.ids.location++,
      kind: folder,
      path: `${HOME}/${FOLDER_NAMES[folder]}`,
      enabled: true,
      online: true,
      in_sync_root: false,
      can_trash: opts.canTrash ?? true,
    };
    this.locations.push(location);
    return location;
  }

  /** Indexes what is on disk for a Location at once (a scan that already ran). */
  index(locationId: number): number {
    const location = this.location(locationId);
    const files = this.disk.get(location.kind as DefaultFolder) ?? [];
    this.items = this.items.filter((i) => i.locationId !== locationId);
    for (const f of files) {
      this.items.push({
        id: this.ids.item++,
        locationId,
        dir: f.dir ?? "",
        name: f.name,
        kind: f.kind ?? "file",
        size: f.kind === "dir" ? 0 : (f.size ?? 1000),
        modified: Date.now() - (f.ageDays ?? 30) * DAY,
        placeholder: f.placeholder ?? false,
        content: f.content,
      });
    }
    this.scans.set(locationId, this.scanView(locationId, "done", files.length));
    return files.length;
  }

  scanView(locationId: number, phase: ScanView["phase"], items: number): ScanView {
    return { location_id: locationId, phase, items, added: items, updated: 0, removed: 0, unreadable: 0, failure: null };
  }

  /** Holds a scan's last step while {@link holdScans}; runs it otherwise. */
  finishScan(finish: () => void) {
    if (this.holdScans) this.held.push(finish);
    else finish();
  }

  releaseScans() {
    this.holdScans = false;
    for (const finish of this.held.splice(0)) finish();
  }

  location(id: number): LocationView {
    const location = this.locations.find((l) => l.id === id);
    if (!location) throw coded("location_not_found");
    return location;
  }

  // —— Items ———————————————————————————————————————————————————————————

  item(id: number): Item | undefined {
    return this.items.find((i) => i.id === id);
  }

  itemView(item: Item): ItemView {
    const location = this.location(item.locationId);
    return {
      id: item.id,
      location_id: item.locationId,
      path: [location.path, item.dir, item.name].filter(Boolean).join("/"),
      name: item.name,
      kind: item.kind,
      size: item.size,
      created: item.modified,
      modified: item.modified,
      last_used: null,
      category: categoryOf(item),
      is_hidden: item.name.startsWith("."),
      is_placeholder: item.placeholder,
      is_screenshot: /^screenshot/i.test(item.name),
      offline: !location.online,
    };
  }

  siblings(item: { locationId: number; dir: string }): Item[] {
    return this.items.filter((i) => i.locationId === item.locationId && i.dir === item.dir);
  }

  // —— Plans ———————————————————————————————————————————————————————————

  /** Stores a plan: the Validator's issues are worked out here, as the real plan store does. */
  plan(kind: string, ops: Omit<Op, "index">[], skipped: SkippedItem[] = []): PlanView {
    const indexed = ops.map((op, index) => ({ ...op, index }));
    if (indexed.length === 0) throw coded("plan_empty");
    const issues: IssueView[] = [];
    for (const op of indexed) {
      if (op.cache) continue;
      const location = this.location(op.locationId);
      const item = op.itemId === null ? undefined : this.item(op.itemId);
      if (op.op === "trash" && !location.can_trash) issues.push(issue(op.index, "no_trash_on_volume", "blocking"));
      if (item?.placeholder) issues.push(issue(op.index, "placeholder", "warning"));
      if (op.op === "move" && item && this.siblings({ locationId: op.locationId, dir: op.toDir ?? "" }).some((s) => s.name === op.name)) {
        issues.push(issue(op.index, "conflict", "blocking"));
      }
    }
    const view: PlanView = {
      id: `plan-${this.ids.plan++}`,
      kind,
      expires_at: Date.now() + 30 * 60 * 1000,
      operations: indexed.map(
        (op): OperationView => ({ index: op.index, op: op.op, name: op.name, size: op.size, new_name: op.newName }),
      ),
      issues,
      skipped,
      bytes: indexed.reduce((sum, op) => sum + op.size, 0),
    };
    this.plans.set(view.id, { view, ops: indexed });
    return view;
  }

  openPlan(id: string): Plan {
    const plan = this.plans.get(id);
    if (!plan) throw coded("plan_not_found");
    return plan;
  }

  // —— Apply ———————————————————————————————————————————————————————————

  /**
   * Runs a stored plan as a batch. Blocking issues skip their operation unless the user settled
   * them: a conflict by a resolution other than `skip`, "no Trash" by the typed count (then the
   * file is deleted for good). `stopAfter` leaves the rest pending as a crash would (recovery).
   */
  apply(
    planId: string,
    choices: { resolution?: string | null; deletePermanently?: number | null; insteadOfTrash?: boolean; stopAfter?: number } = {},
  ): { batch: Batch; report: BatchReportView } {
    const plan = this.openPlan(planId);
    this.plans.delete(planId);
    const blocking = (index: number) => plan.view.issues.filter((i) => i.operation === index && i.severity === "blocking").map((i) => i.code);
    const noTrash = plan.ops.filter((op) => blocking(op.index).includes("no_trash_on_volume")).length;
    const permanent = noTrash > 0 && choices.deletePermanently === noTrash;
    const batch: Batch = { view: this.batchView(plan.view.kind), entries: [] };
    this.batches.push(batch);
    plan.ops.forEach((op, n) => {
      const entry: Entry = { view: this.entryView(op), op, before: null };
      batch.entries.push(entry);
      if (choices.stopAfter !== undefined && n >= choices.stopAfter) return;
      const codes = blocking(op.index).filter(
        (code) => !(code === "conflict" && choices.resolution && choices.resolution !== "skip") && !(code === "no_trash_on_volume" && permanent),
      );
      if (codes.length > 0) return this.settle(entry, "skipped", codes[0] === "no_trash_on_volume" ? "no_trash_on_volume" : codes[0]!);
      this.run(entry, choices.resolution ?? null, choices.insteadOfTrash || (permanent && blocking(op.index).includes("no_trash_on_volume")));
    });
    this.count(batch, choices.stopAfter === undefined ? undefined : "interrupted");
    return { batch, report: this.report(batch) };
  }

  /** Runs one step, or records why it couldn't. */
  private run(entry: Entry, resolution: string | null, permanent = false) {
    const { op } = entry;
    if (op.cache) {
      this.cleanedCaches.add(op.cache);
      if (permanent) entry.permanent = true;
      return this.settle(entry, "done");
    }
    if (op.op === "create_dir") {
      const id = this.ids.item++;
      this.items.push({ id, locationId: op.locationId, dir: "", name: op.name, kind: "dir", size: 0, modified: Date.now(), placeholder: false });
      op.itemId = id;
      return this.settle(entry, "done");
    }
    const item = op.itemId === null ? undefined : this.item(op.itemId);
    if (!item) return this.settle(entry, "failed", "not_found");
    entry.before = { ...item };
    if (op.op === "trash") {
      this.items = this.items.filter((i) => i !== item);
      if (permanent) entry.permanent = true;
      else this.trash.push(item);
    } else if (op.op === "rename") {
      if (this.siblings(item).some((s) => s !== item && s.name === op.newName)) return this.settle(entry, "skipped", "conflict");
      item.name = op.newName!;
    } else if (op.op === "move") {
      const taken = this.siblings({ locationId: op.locationId, dir: op.toDir ?? "" }).find((s) => s.name === item.name);
      if (taken && resolution === "replace") {
        this.items = this.items.filter((i) => i !== taken);
        this.trash.push(taken);
      } else if (taken) {
        item.name = keepBoth(item.name, this.siblings({ locationId: op.locationId, dir: op.toDir ?? "" }));
        entry.view.new_name = item.name;
      }
      item.dir = op.toDir ?? "";
    }
    item.modified = Date.now();
    this.settle(entry, "done");
  }

  private settle(entry: Entry, status: string, code: string | null = null) {
    entry.view.status = status;
    entry.view.error_code = code;
  }

  /** Runs what an interrupted batch left pending (Resume). */
  resume(batchId: number): BatchReportView {
    const batch = this.batch(batchId);
    if (batch.view.status !== "interrupted") throw coded("batch_not_resumable");
    for (const entry of batch.entries) if (entry.view.status === "pending") this.run(entry, null);
    this.count(batch);
    return this.report(batch);
  }

  // —— Undo ————————————————————————————————————————————————————————————

  /** Puts back what a batch did (or the picked operations of it), newest step first, as a new
   * batch that `undoes` it. Something changed since is left alone with a reason. */
  undo(batchId: number, operations: number[] | null, rollback = false): UndoReportView {
    const original = this.batch(batchId);
    if (!rollback && !["completed", "partial"].includes(original.view.status)) throw coded("batch_not_undoable");
    const picked = original.entries.filter(
      (e) => e.view.status === "done" && (operations === null || operations.includes(e.view.operation)),
    );
    if (picked.length === 0) throw coded("undo_nothing_picked");
    const batch: Batch = { view: { ...this.batchView("undo"), undoes: batchId }, entries: [] };
    this.batches.push(batch);
    const skipped: UndoSkipView[] = [];
    for (const done of [...picked].reverse()) {
      const op: Op = { ...done.op, index: batch.entries.length };
      const entry: Entry = { view: this.entryView(op), op, before: null };
      batch.entries.push(entry);
      const why = this.putBack(done);
      if (why) {
        skipped.push({ operation: done.view.operation, code: why, name: done.op.name });
        this.settle(entry, "skipped", why);
      } else {
        this.settle(entry, "done");
      }
    }
    this.count(batch);
    if (rollback) original.view.status = "rolled_back";
    return { report: this.report(batch), skipped, changed: 0 };
  }

  /** `null` when it is back, else the `UndoSkipReason` code. */
  private putBack(entry: Entry): string | null {
    const { op, before, permanent } = entry;
    if (permanent) return "permanently_deleted";
    if (op.op === "create_dir") {
      if (this.items.some((i) => i.locationId === op.locationId && i.dir === op.name)) return "identity_mismatch";
      this.items = this.items.filter((i) => i.id !== op.itemId);
      return null;
    }
    if (!before) return "not_found";
    if (op.op === "trash") {
      const trashed = this.trash.find((i) => i.id === before.id);
      if (!trashed) return "not_found";
      this.trash = this.trash.filter((i) => i !== trashed);
      this.items.push({ ...before });
      return null;
    }
    const item = this.item(before.id);
    if (!item) return "not_found";
    item.name = before.name;
    item.dir = before.dir;
    return null;
  }

  // —— Batches —————————————————————————————————————————————————————————

  batch(id: number): Batch {
    const batch = this.batches.find((b) => b.view.id === id);
    if (!batch) throw coded("batch_not_found");
    return batch;
  }

  private batchView(source: string): HistoryBatch {
    return {
      id: this.ids.batch++,
      source,
      status: "running",
      created_at: Date.now(),
      op_count: 0,
      bytes: 0,
      done: 0,
      failed: 0,
      skipped: 0,
      unknown: 0,
      pending: 0,
      undoes: null,
    };
  }

  private entryView(op: Op): HistoryEntry {
    return { id: this.ids.entry++, operation: op.index, op: op.op, name: op.name, new_name: op.newName, status: "pending", error_code: null };
  }

  /** Counts the outcomes and sets the status. Like the backend, it counts files: a folder made on
   * the way (or removed by its Undo) isn't counted, but leaves the batch partial if not done. */
  private count(batch: Batch, status?: string) {
    const files = batch.entries.filter((e) => e.op.op !== "create_dir");
    const by = (s: string) => files.filter((e) => e.view.status === s).length;
    const v = batch.view;
    v.op_count = files.length;
    v.bytes = batch.entries.reduce((sum, e) => sum + e.op.size, 0);
    v.done = by("done");
    v.failed = by("failed");
    v.skipped = by("skipped");
    v.pending = by("pending");
    v.status = status ?? (batch.entries.every((e) => e.view.status === "done") ? "completed" : "partial");
  }

  report(batch: Batch): BatchReportView {
    const v = batch.view;
    const errors = new Map<string, number>();
    for (const e of batch.entries) if (e.view.error_code) errors.set(e.view.error_code, (errors.get(e.view.error_code) ?? 0) + 1);
    return {
      batch_id: v.id,
      status: v.status,
      ops_total: v.op_count,
      done: v.done,
      deleted: batch.entries.filter((e) => e.permanent && e.view.status === "done").length,
      skipped: v.skipped,
      failed: v.failed,
      unknown: 0,
      bytes_done: batch.entries.filter((e) => e.view.status === "done").reduce((sum, e) => sum + e.op.size, 0),
      errors: [...errors].map(([code, count]) => ({ code, count })),
    };
  }

  /** The Locations a batch touched: what the backend scans again after it. */
  touched(batchId: number): number[] {
    return [...new Set(this.batch(batchId).entries.map((e) => e.op.locationId))];
  }

  entries(batchId: number): HistoryEntry[] {
    return this.batch(batchId).entries.map((e) => e.view);
  }
}

function issue(operation: number, code: string, severity: string): IssueView {
  return { operation, code, severity, params: {} };
}

/** "a.txt" → "a 2.txt", the first free number. */
function keepBoth(name: string, siblings: Item[]): string {
  const dot = name.lastIndexOf(".");
  const [stem, ext] = dot > 0 ? [name.slice(0, dot), name.slice(dot)] : [name, ""];
  for (let n = 2; ; n++) {
    const candidate = `${stem} ${n}${ext}`;
    if (!siblings.some((s) => s.name === candidate)) return candidate;
  }
}
