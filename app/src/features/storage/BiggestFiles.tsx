// SPDX-License-Identifier: GPL-3.0-or-later
import { FolderSearch, Trash2 } from "lucide-react";
import { useState } from "react";
import { FormattedMessage, useIntl } from "react-intl";

import type { BigFileView, StorageAtInput } from "../../bindings";
import { BUTTON_SM } from "../../components/Banner";
import { IconButton } from "../../components/IconButton";
import { formatBytes } from "../../i18n/format";
import { iconFor } from "../browse/model";
import { useBiggestFiles } from "./useStorage";

/** The biggest files of a level, wherever they are in it: pick a few and delete them together. */
export function BiggestFiles({
  at,
  onPreview,
  onReveal,
  onDelete,
}: {
  at: StorageAtInput;
  onPreview: (id: number, name: string) => void;
  onReveal: (id: number) => void;
  onDelete: (files: { id: number; name: string; bytes: number }[]) => void;
}) {
  const intl = useIntl();
  const files = useBiggestFiles(at);
  const [picked, setPicked] = useState<ReadonlySet<number>>(new Set());
  // A deleted file leaves the list, and the selection with it.
  const list = files.data ?? [];
  const selected = list.flatMap((f) => (f.entry.item_id !== null && picked.has(f.entry.item_id) ? [plain(f)] : []));
  const toggle = (id: number) => {
    const next = new Set(picked);
    if (!next.delete(id)) next.add(id);
    setPicked(next);
  };
  if (!files.isError && list.length === 0) return null;
  return (
    <section aria-labelledby="storage-files" className="grid gap-1 rounded-lg border border-border bg-surface p-2 shadow-1">
      <div className="flex flex-wrap items-center gap-2 px-1.5 pt-1.5">
        <h2 id="storage-files" className="font-semibold">
          <FormattedMessage id="storage.files" />
        </h2>
        <span role="status" className="me-auto text-[12.5px] text-muted">
          <FormattedMessage
            id="storage.files.selected"
            values={{ count: selected.length, size: formatBytes(intl, selected.reduce((sum, f) => sum + f.bytes, 0)) }}
          />
        </span>
        <button type="button" disabled={selected.length === 0} onClick={() => onDelete(selected)} className={BUTTON_SM}>
          <Trash2 size={14} aria-hidden="true" />
          <FormattedMessage id="storage.files.delete" />
        </button>
      </div>
      {files.isError && (
        <p role="alert" className="px-1.5 pb-1.5 text-comb">
          <FormattedMessage id="storage.files.error" />
        </p>
      )}
      <ul className="grid max-h-[420px] overflow-auto">
        {list.map((file) => {
          const { id, name, bytes } = plain(file);
          const { icon: Icon, color } = iconFor(file.entry);
          return (
            <li key={id} className="flex items-center gap-1 ps-1.5">
              <input
                type="checkbox"
                aria-label={intl.formatMessage({ id: "storage.files.select" }, { name })}
                checked={picked.has(id)}
                onChange={() => toggle(id)}
                className="m-0 size-6 shrink-0 accent-yolk"
              />
              <button
                type="button"
                onClick={() => onPreview(id, name)}
                className="flex min-h-[34px] min-w-0 flex-1 items-center gap-2 rounded-md px-1.5 text-start hover:bg-surface-2"
              >
                <Icon size={16} strokeWidth={1.9} aria-hidden="true" className={`shrink-0 ${color}`} />
                <span className="min-w-0 truncate" title={name}>
                  {name}
                </span>
                <span className="min-w-0 flex-1 truncate text-[12.5px] text-muted">
                  <FormattedMessage id="storage.files.folder" values={{ folder: file.folder }} />
                </span>
                <span className="shrink-0 text-muted tabular-nums">{formatBytes(intl, bytes)}</span>
              </button>
              <IconButton label={intl.formatMessage({ id: "storage.reveal" }, { name })} icon={FolderSearch} onClick={() => onReveal(id)} />
            </li>
          );
        })}
      </ul>
    </section>
  );
}

const plain = ({ entry }: BigFileView) => ({ id: entry.item_id ?? 0, name: entry.name, bytes: entry.bytes ?? 0 });
