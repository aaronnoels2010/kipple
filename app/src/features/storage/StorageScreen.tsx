// SPDX-License-Identifier: GPL-3.0-or-later
// The storage map (FUNCTIONAL_PLAN §7): how full the disks are, and what takes the space, a level
// at a time. The map is for the eye and the mouse; the list beside it has the same entries for
// the keyboard and screen readers, with what can be done with each.
import { ChevronRight, FolderSearch, Trash2 } from "lucide-react";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { FormattedMessage, useIntl } from "react-intl";

import type { LocationView, StorageAtInput, StorageDiskView, StorageEntryView, StorageLevelView } from "../../bindings";
import { EmptyState } from "../../components/EmptyState";
import { IconButton } from "../../components/IconButton";
import { PreviewDrawer } from "../../preview/PreviewDrawer";
import { formatBytes, formatFiles, trashName } from "../../i18n/format";
import { currentOs } from "../../shell/platform";
import { ConfirmOpenDialog } from "../browse/ConfirmOpenDialog";
import { locationName } from "../browse/format";
import { CATEGORIES, iconFor } from "../browse/model";
import { ItemPreview } from "../browse/QuickLook";
import { BackendError } from "../browse/useItems";
import { useLocations } from "../browse/useLocations";
import { useOpenItem } from "../browse/useOpenItem";
import { TrashBanner } from "../overview/TrashBanner";
import { TrashDialog } from "../plans/TrashDialog";
import { BiggestFiles } from "./BiggestFiles";
import { treemap } from "./treemap";
import { useStorageDisks, useStorageLevel, useStorageRefresh } from "./useStorage";
import { WholeDisk } from "./WholeDisk";
import { WhyFull } from "./WhyFull";

const CARD = "rounded-lg border border-border bg-surface shadow-1";
const ALL: StorageAtInput = { kind: "all" };
const ASPECT = 16 / 9;
const VIEWS = [
  { view: "why", label: "storage.view.why" },
  { view: "map", label: "storage.view.map" },
] as const;

/** A level on the way to the one on screen. */
interface Crumb {
  at: StorageAtInput;
  name: string;
}

/** An entry as the map and the list show it. */
interface Block {
  key: string;
  name: string;
  entry: StorageEntryView;
  /** The level it opens; `null` for a file. */
  opens: StorageAtInput | null;
}

/** Whether it has a preview: a file does, a folder or an app doesn't. */
const previews = ({ entry }: Block) => entry.kind === "file" && entry.item_id !== null;

const COLORS: Record<string, string> = {
  images: "--cat-image",
  screenshots: "--cat-shot",
  videos: "--cat-video",
  audio: "--cat-audio",
  documents: "--cat-doc",
  spreadsheets: "--cat-doc",
  presentations: "--cat-doc",
  pdfs: "--cat-doc",
  ebooks: "--cat-doc",
  archives: "--cat-archive",
  installers: "--cat-installer",
  code: "--cat-code",
};
/** A tint of the type's colour, so the text on it keeps the contrast it has on the surface. */
const tint = (entry: StorageEntryView) =>
  `color-mix(in srgb, var(${entry.kind === "dir" ? "--yolk" : (COLORS[entry.category] ?? "--border-strong")}) 24%, var(--surface))`;

function blocksOf(level: StorageLevelView, locations: LocationView[]): Block[] {
  return level.entries.map((entry) => {
    const folder = entry.kind === "dir";
    if (entry.item_id !== null) {
      return { key: `i${entry.item_id}`, name: entry.name, entry, opens: folder ? { kind: "item", id: entry.item_id } : null };
    }
    // Without an Item it is a Location, or a folder a scan is rewriting (that one has a name).
    if (entry.name) return { key: `n${entry.name}`, name: entry.name, entry, opens: null };
    const location = locations.find((l) => l.id === entry.location_id);
    return { key: `l${entry.location_id}`, name: location ? locationName(location) : "", entry, opens: { kind: "location", id: entry.location_id } };
  });
}

export function StorageScreen() {
  const intl = useIntl();
  const [view, setView] = useState<"why" | "map">("why");
  const [path, setPath] = useState<Crumb[]>([]);
  const at = path.at(-1)?.at ?? ALL;
  const level = useStorageLevel(at);
  // For the disks. It adds up every file, so inside a folder the last answer will do.
  const all = useStorageLevel(ALL, path.length === 0);
  const disks = useStorageDisks();
  const locations = useLocations();
  useStorageRefresh();
  const opener = useOpenItem();
  const [trashing, setTrashing] = useState<{ files: { id: number; name: string }[]; bytes: number } | null>(null);
  const [previewing, setPreviewing] = useState<{ id: number; name: string } | null>(null);
  const previewFrom = useRef<HTMLElement | null>(null);
  const trashIds = useMemo(() => trashing?.files.map((f) => f.id) ?? null, [trashing]);
  const closeTrash = useCallback(() => setTrashing(null), []);

  // The folder on screen was moved, trashed or switched off: one level up.
  const gone = path.length > 0 && level.error instanceof BackendError && level.error.code === "storage_not_found";
  useEffect(() => {
    if (gone) setPath((p) => p.slice(0, -1));
  }, [gone]);

  const empty = path.length === 0 && level.data?.files === 0;
  let body;
  if (level.isError && !gone) {
    body = (
      <p role="alert" className="rounded-md bg-comb-soft px-3 py-2 text-comb">
        <FormattedMessage id="storage.error" />
        <button type="button" onClick={() => void level.refetch()} className="ms-3 font-semibold underline">
          <FormattedMessage id="locations.retry" />
        </button>
      </p>
    );
  } else if (!level.data || !locations.data) {
    body = (
      <p role="status" className="text-muted">
        <FormattedMessage id="storage.loading" />
      </p>
    );
  } else if (empty) {
    body = (
      <div className="grid place-content-center py-10">
        <EmptyState hen="nesting" title={<FormattedMessage id="empty.storage.title" />} body={<FormattedMessage id="empty.storage.body" />} />
      </div>
    );
  } else {
    const blocks = blocksOf(level.data, locations.data);
    // A folder opens its level, a file its preview.
    const open = (block: Block) => {
      if (block.opens) return setPath([...path, { at: block.opens, name: block.name }]);
      const id = block.entry.item_id;
      if (previews(block) && id !== null) preview(id, block.name);
    };
    const preview = (id: number, name: string) => {
      // The map isn't focusable, and WebKit doesn't focus a clicked button: then it is the path.
      const from = document.activeElement;
      previewFrom.current =
        from instanceof HTMLElement && from !== document.body ? from : document.querySelector<HTMLElement>('main [aria-current="location"]');
      setPreviewing({ id, name });
    };
    body = (
      <>
        <p className="text-muted">
          <FormattedMessage
            id="storage.total"
            values={{ size: formatBytes(intl, level.data.bytes ?? 0), files: formatFiles(intl, level.data.files ?? 0) }}
          />
        </p>
        <div className="grid items-start gap-4 lg:grid-cols-[1.4fr_1fr]">
          <div className="grid gap-4">
            <TreeMap blocks={blocks} onOpen={open} />
            <Types level={level.data} />
          </div>
          <EntryList
            level={level.data}
            blocks={blocks}
            onOpen={open}
            onReveal={(id) => void opener.reveal(id)}
            onTrash={(id, name, bytes) => setTrashing({ files: [{ id, name }], bytes })}
          />
        </div>
        <BiggestFiles
          key={JSON.stringify(at)}
          at={at}
          onPreview={preview}
          onReveal={(id) => void opener.reveal(id)}
          onDelete={(files) => setTrashing({ files, bytes: files.reduce((sum, f) => sum + f.bytes, 0) })}
        />
      </>
    );
  }

  return (
    <div className="grid gap-4">
      {disks.data && !disks.isError && locations.data && <Disks disks={disks.data} locations={locations.data} sizes={all.data?.entries} />}
      {disks.isError && (
        <p role="status" className="text-muted">
          <FormattedMessage id="storage.disks.error" />
        </p>
      )}
      <TrashBanner />
      <div role="group" aria-label={intl.formatMessage({ id: "storage.view" })} className="flex flex-wrap gap-1.5">
        {VIEWS.map((v) => (
          <button
            key={v.view}
            type="button"
            aria-pressed={view === v.view}
            onClick={() => setView(v.view)}
            className={`h-[34px] rounded-md border px-3 font-semibold ${
              view === v.view ? "border-border bg-surface text-text shadow-1" : "border-transparent text-muted hover:bg-surface-2 hover:text-text"
            }`}
          >
            <FormattedMessage id={v.label} />
          </button>
        ))}
      </div>
      {view === "why" && (
        <div className="grid gap-4">
          <WholeDisk />
          <WhyFull locations={locations.data ?? []} />
        </div>
      )}
      {view === "map" && !empty && <Breadcrumbs path={path} onGo={(depth) => setPath(path.slice(0, depth))} />}
      {opener.error && (
        <p role="alert" className="flex items-center justify-between gap-3 rounded-md bg-comb-soft px-3 py-2 text-comb">
          <FormattedMessage id={opener.error} />
          <button type="button" onClick={opener.dismissError} className="rounded-sm font-semibold underline">
            <FormattedMessage id="open.dismiss" />
          </button>
        </p>
      )}
      {view === "map" && body}
      <PreviewDrawer open={previewing !== null} title={previewing?.name} wide onClose={() => setPreviewing(null)} returnFocus={previewFrom}>
        {previewing && <ItemPreview itemId={previewing.id} tall onOpenDefault={() => void opener.open(previewing.id)} />}
      </PreviewDrawer>
      <ConfirmOpenDialog request={opener.pending} onConfirm={opener.confirm} onCancel={opener.cancel} />
      <TrashDialog itemIds={trashIds} itemName={(id) => trashing?.files.find((f) => f.id === id)?.name} bytes={trashing?.bytes} onClose={closeTrash} />
    </div>
  );
}

/** How full each disk is, and how much of that is in the folders Kipple looks at: often little,
 * so cleaning those can't free much. */
function Disks({ disks, locations, sizes }: { disks: StorageDiskView[]; locations: LocationView[]; sizes?: StorageEntryView[] }) {
  const intl = useIntl();
  return (
    <ul aria-label={intl.formatMessage({ id: "storage.disks" })} className="grid gap-2.5 sm:grid-cols-2">
      {disks.map((disk) => {
        const total = disk.total ?? 0;
        const free = disk.free ?? 0;
        const used = Math.max(0, total - free);
        const inside = sizes?.filter((e) => disk.location_ids.includes(e.location_id));
        const yours = inside && Math.min(used, inside.reduce((sum, e) => sum + (e.bytes ?? 0), 0));
        const taken =
          yours === undefined
            ? [{ id: "storage.disk.used", bytes: used, color: "bg-faint" }]
            : [
                { id: "storage.disk.yours", bytes: yours, color: "bg-yolk" },
                { id: "storage.disk.other", bytes: used - yours, color: "bg-faint" },
              ];
        const parts = [...taken, { id: "storage.disk.rest", bytes: free, color: "bg-surface-3" }];
        const names = locations.filter((l) => disk.location_ids.includes(l.id)).map(locationName);
        return (
          <li key={disk.location_ids[0]} className={`${CARD} grid gap-1.5 p-3.5`}>
            <b className={`font-semibold ${total > 0 && used / total >= 0.9 ? "text-comb" : ""}`}>
              <FormattedMessage id="storage.disk.free" values={{ free: formatBytes(intl, free), total: formatBytes(intl, total) }} />
            </b>
            <span aria-hidden="true" className="flex h-2 overflow-hidden rounded-full bg-surface-3">
              {taken.map((p) => (
                <span key={p.id} className={p.color} style={{ width: `${total > 0 ? (p.bytes / total) * 100 : 0}%` }} />
              ))}
            </span>
            <ul className="grid gap-0.5 text-[12.5px]">
              {parts.map((p) => (
                <li key={p.id} className="flex items-center gap-2">
                  <span aria-hidden="true" className={`size-2.5 shrink-0 rounded-full border border-border ${p.color}`} />
                  <span className="min-w-0 flex-1 text-muted">
                    <FormattedMessage id={p.id} values={{ folders: intl.formatList(names) }} />
                  </span>
                  <span className="tabular-nums">{formatBytes(intl, p.bytes)}</span>
                </li>
              ))}
            </ul>
          </li>
        );
      })}
    </ul>
  );
}

function Breadcrumbs({ path, onGo }: { path: Crumb[]; onGo: (depth: number) => void }) {
  const intl = useIntl();
  const names = [intl.formatMessage({ id: "sidebar.allLocations" }), ...path.map((c) => c.name)];
  // Opening a level removes the button that did it: the focus goes to where you are now.
  const here = useRef<HTMLButtonElement>(null);
  const shown = useRef(path.length);
  useEffect(() => {
    if (shown.current === path.length) return;
    shown.current = path.length;
    if (document.activeElement === document.body) here.current?.focus();
  }, [path.length]);
  return (
    <nav aria-label={intl.formatMessage({ id: "storage.path" })}>
      <ol className="flex flex-wrap items-center gap-1">
        {names.map((name, depth) => (
          <li key={depth} className="flex min-w-0 items-center gap-1">
            {depth > 0 && <ChevronRight size={14} aria-hidden="true" className="shrink-0 text-muted" />}
            <button
              type="button"
              ref={depth === path.length ? here : undefined}
              aria-current={depth === path.length ? "location" : undefined}
              onClick={() => onGo(depth)}
              className={`max-w-[240px] truncate rounded-sm px-1 py-0.5 ${depth === path.length ? "font-semibold text-text" : "text-muted hover:text-text"}`}
            >
              {name}
            </button>
          </li>
        ))}
      </ol>
    </nav>
  );
}

/** The map. Hidden from screen readers and the keyboard: the list has the same entries. */
function TreeMap({ blocks, onOpen }: { blocks: Block[]; onOpen: (block: Block) => void }) {
  const intl = useIntl();
  const rects = treemap(blocks.map((b) => b.entry.bytes ?? 0), ASPECT);
  if (rects.length === 0) return null;
  return (
    <div aria-hidden="true" data-testid="treemap" className={`${CARD} relative aspect-video overflow-hidden`}>
      {blocks.map((block, i) => {
        const rect = rects[i]!;
        const size = formatBytes(intl, block.entry.bytes ?? 0);
        return (
          <div
            key={block.key}
            title={`${block.name} · ${size}`}
            onClick={() => onOpen(block)}
            className={`absolute overflow-hidden border border-bg p-1.5 text-[12px] leading-tight ${
              block.opens || previews(block) ? "cursor-pointer hover:brightness-95" : ""
            }`}
            style={{
              left: `${rect.x}%`,
              top: `${rect.y}%`,
              width: `${rect.width}%`,
              height: `${rect.height}%`,
              background: tint(block.entry),
            }}
          >
            {rect.width > 11 && rect.height > 11 && (
              <>
                <b className="block truncate font-semibold">{block.name}</b>
                <span className="block truncate">{size}</span>
              </>
            )}
          </div>
        );
      })}
    </div>
  );
}

/** What the space on this level is, by type. */
function Types({ level }: { level: StorageLevelView }) {
  const intl = useIntl();
  if (level.categories.length === 0) return null;
  return (
    <section className={`${CARD} grid gap-2 p-3.5`}>
      <h2 className="font-semibold">
        <FormattedMessage id="storage.types" />
      </h2>
      <ul className="grid gap-x-6 gap-y-1.5 sm:grid-cols-2">
        {level.categories.map(({ category, bytes }) => {
          const type = CATEGORIES.find((c) => c.code === category) ?? CATEGORIES.at(-1)!;
          const Icon = type.icon;
          return (
            <li key={category} className="flex items-center gap-2 text-[13px]">
              <Icon size={15} strokeWidth={1.9} aria-hidden="true" className={type.color} />
              <span className="min-w-0 flex-1 truncate">
                <FormattedMessage id={type.label} />
              </span>
              <span className="text-muted tabular-nums">{formatBytes(intl, bytes ?? 0)}</span>
            </li>
          );
        })}
      </ul>
    </section>
  );
}

function EntryList({
  level,
  blocks,
  onOpen,
  onReveal,
  onTrash,
}: {
  level: StorageLevelView;
  blocks: Block[];
  onOpen: (block: Block) => void;
  onReveal: (id: number) => void;
  onTrash: (id: number, name: string, bytes: number) => void;
}) {
  const intl = useIntl();
  const trash = trashName(intl, currentOs());
  return (
    <section className={`${CARD} grid gap-1 p-2`}>
      <h2 className="px-1.5 pt-1.5 font-semibold">
        <FormattedMessage id="storage.biggest" />
      </h2>
      {blocks.length === 0 && (
        <p className="px-1.5 pb-1.5 text-muted">
          <FormattedMessage id="storage.nothing" />
        </p>
      )}
      <ul className="grid">
        {blocks.map((block) => {
          const { icon: Icon, color } = iconFor(block.entry);
          const id = block.entry.item_id;
          const text = (
            <>
              <Icon size={16} strokeWidth={1.9} aria-hidden="true" className={`shrink-0 ${color}`} />
              <span className="min-w-0 flex-1 truncate" title={block.name}>
                {block.name}
              </span>
              <span className="shrink-0 text-muted tabular-nums">{formatBytes(intl, block.entry.bytes ?? 0)}</span>
            </>
          );
          const row = "flex min-h-[34px] min-w-0 flex-1 items-center gap-2 rounded-md px-1.5 text-start";
          return (
            <li key={block.key} className="flex items-center gap-1">
              {block.opens || previews(block) ? (
                <button type="button" onClick={() => onOpen(block)} className={`${row} hover:bg-surface-2`}>
                  {text}
                </button>
              ) : (
                <span className={row}>{text}</span>
              )}
              {id !== null && (
                <>
                  <IconButton label={intl.formatMessage({ id: "storage.reveal" }, { name: block.name })} icon={FolderSearch} onClick={() => onReveal(id)} />
                  <IconButton
                    label={intl.formatMessage({ id: "storage.trash" }, { name: block.name, trash })}
                    icon={Trash2}
                    onClick={() => onTrash(id, block.name, block.entry.bytes ?? 0)}
                  />
                </>
              )}
            </li>
          );
        })}
      </ul>
      {(level.rest ?? 0) > 0 && (
        <p className="px-1.5 pb-1.5 text-[12.5px] text-muted">
          <FormattedMessage id="storage.rest" values={{ count: level.rest ?? 0, size: formatBytes(intl, level.rest_bytes ?? 0) }} />
        </p>
      )}
    </section>
  );
}
