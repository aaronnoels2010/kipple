// SPDX-License-Identifier: GPL-3.0-or-later
// Images, SVG included, only ever through <img>: in an <img> an SVG's scripts never run.
import { useEffect, useState } from "react";
import { useIntl } from "react-intl";

import { Notice } from "./Notice";

export function ImagePreview({ url, onOpenDefault }: { url: string; onOpenDefault?: () => void }) {
  const intl = useIntl();
  const [failed, setFailed] = useState(false);
  useEffect(() => setFailed(false), [url]);
  // HEIC outside macOS, a damaged file, a format the webview lacks: say so, offer the way out.
  if (failed) return <Notice onOpenDefault={onOpenDefault}>{intl.formatMessage({ id: "preview.image.failed" })}</Notice>;
  return (
    <div className="grid h-full place-items-center overflow-auto rounded-md bg-surface-2 p-2">
      <img
        src={url}
        alt={intl.formatMessage({ id: "preview.image.alt" })}
        onError={() => setFailed(true)}
        className="max-h-full max-w-full object-contain"
      />
    </div>
  );
}
