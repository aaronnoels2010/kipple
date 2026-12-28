// SPDX-License-Identifier: GPL-3.0-or-later
import { X } from "lucide-react";
import { FormattedMessage, useIntl } from "react-intl";

import type { ItemView } from "../../bindings";
import { IconButton } from "../../components/IconButton";
import { PreviewPane } from "../../preview/PreviewPane";
import { MetadataPanel } from "./MetadataPanel";
import { useDebounced } from "./useItems";
import { useCacheMeta, useItemDetail } from "./useItemDetail";

/** The preview and the metadata of one Item. */
export function ItemPreview({
  itemId,
  tall = false,
  preview = true,
  onOpenDefault,
}: {
  itemId: number;
  tall?: boolean;
  /** Folders and apps have details, but nothing to preview. */
  preview?: boolean;
  onOpenDefault: () => void;
}) {
  const detail = useItemDetail(itemId);
  const cacheMeta = useCacheMeta(itemId);
  return (
    <>
      {preview && (
        <div className={`shrink-0 ${tall ? "h-[55vh]" : "h-80"}`}>
          <PreviewPane itemId={itemId} onMeta={cacheMeta} onOpenDefault={onOpenDefault} />
        </div>
      )}
      {detail.data ? (
        <MetadataPanel detail={detail.data} />
      ) : (
        detail.isError && (
          <p role="alert" className="text-comb">
            <FormattedMessage id="quicklook.metaFailed" />
          </p>
        )
      )}
    </>
  );
}

/** A held arrow key passes many Items: only one it rests on is read. */
const SETTLE_MS = 150;

/** Quick look (K-3.4): the selected Item, beside the list. The selection drives it, so the arrow
 * keys in the list move it from Item to Item. */
export function QuickLook({
  item,
  onOpenDefault,
  onClose,
}: {
  item: ItemView;
  onOpenDefault: () => void;
  onClose: () => void;
}) {
  const intl = useIntl();
  const shown = useDebounced(item, SETTLE_MS);
  return (
    <aside
      aria-label={intl.formatMessage({ id: "quicklook.label" })}
      className="flex min-h-0 w-[min(26rem,42%)] shrink-0 flex-col gap-3 overflow-auto rounded-lg border border-border bg-surface p-3"
    >
      <div className="flex justify-end">
        <IconButton icon={X} label={intl.formatMessage({ id: "quicklook.close" })} onClick={onClose} />
      </div>
      <ItemPreview itemId={shown.id} preview={shown.kind === "file"} onOpenDefault={onOpenDefault} />
    </aside>
  );
}
