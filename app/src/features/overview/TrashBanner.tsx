// SPDX-License-Identifier: GPL-3.0-or-later
import { ExternalLink, Trash2 } from "lucide-react";
import { useState } from "react";
import { FormattedMessage, useIntl } from "react-intl";

import { commands } from "../../bindings";
import { Banner, BUTTON_SM } from "../../components/Banner";
import { formatBytes, trashName } from "../../i18n/format";
import { currentOs } from "../../shell/platform";
import { useTrashUsage } from "./useOverview";

/**
 * DESIGN.md §9: what is in the Trash still takes space until the Trash is emptied. Emptying is
 * the system's to do, it can't be undone: the button only opens the Trash.
 */
export function TrashBanner() {
  const intl = useIntl();
  const usage = useTrashUsage();
  const [failed, setFailed] = useState(false);
  const trash = trashName(intl, currentOs());
  if (!usage.data?.items) return null;
  const { bytes, items, only_kipple } = usage.data;
  const open = async () => {
    const result = await commands.trashOpen().catch(() => ({ status: "error" }));
    setFailed(result.status === "error");
  };
  return (
    <Banner
      kind="ok"
      icon={Trash2}
      title={
        <FormattedMessage
          id={only_kipple ? "overview.trash.kipple" : "overview.trash.title"}
          // A folder that macOS keeps closed has no size: then the count.
          values={{ sized: String(!!bytes), size: formatBytes(intl, bytes ?? 0), items, trash }}
        />
      }
      actions={
        <button type="button" onClick={() => void open()} className={BUTTON_SM}>
          <ExternalLink size={14} aria-hidden="true" />
          <FormattedMessage id="overview.trash.open" values={{ trash }} />
        </button>
      }
    >
      <FormattedMessage id="overview.trash.body" values={{ trash }} />
      {failed && (
        <span role="alert" className="block text-comb">
          <FormattedMessage id="overview.trash.openFailed" values={{ trash }} />
        </span>
      )}
    </Banner>
  );
}
