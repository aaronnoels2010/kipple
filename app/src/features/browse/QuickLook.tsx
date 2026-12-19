// SPDX-License-Identifier: GPL-3.0-or-later
import { X } from "lucide-react";
import { FormattedMessage, useIntl } from "react-intl";

import { IconButton } from "../../components/IconButton";
import { PreviewPane } from "../../preview/PreviewPane";
import { MetadataPanel } from "./MetadataPanel";
import { useCacheMeta, useItemDetail } from "./useItemDetail";

/** Quick look (K-3.4): the preview and the metadata of the selected Item, beside the list. The
 * selection drives it, so the arrow keys in the list move it from Item to Item. */
export function QuickLook({
  itemId,
  onOpenDefault,
  onClose,
}: {
  itemId: number;
  onOpenDefault: () => void;
  onClose: () => void;
}) {
  const intl = useIntl();
  const detail = useItemDetail(itemId);
  const cacheMeta = useCacheMeta(itemId);
  return (
    <aside
      aria-label={intl.formatMessage({ id: "quicklook.label" })}
      className="flex min-h-0 w-[26rem] shrink-0 flex-col gap-3 overflow-auto rounded-lg border border-border bg-surface p-3"
    >
      <div className="flex justify-end">
        <IconButton icon={X} label={intl.formatMessage({ id: "quicklook.close" })} onClick={onClose} />
      </div>
      <div className="h-80 shrink-0">
        <PreviewPane itemId={itemId} onMeta={cacheMeta} onOpenDefault={onOpenDefault} />
      </div>
      {detail.data ? (
        <MetadataPanel detail={detail.data} />
      ) : (
        detail.isError && (
          <p role="alert" className="text-comb">
            <FormattedMessage id="quicklook.metaFailed" />
          </p>
        )
      )}
    </aside>
  );
}
