// SPDX-License-Identifier: GPL-3.0-or-later
// Images, SVG included, only ever through <img>: in an <img> an SVG's scripts never run.
import { useIntl } from "react-intl";

import { Notice } from "./Notice";
import { useFailed } from "./useFailed";

export function ImagePreview({ url, onOpenDefault }: { url: string; onOpenDefault?: () => void }) {
  const intl = useIntl();
  const [failed, fail] = useFailed(url);
  // HEIC outside macOS, a damaged file, a format the webview lacks: say so, offer the way out.
  if (failed) return <Notice onOpenDefault={onOpenDefault}>{intl.formatMessage({ id: "preview.image.failed" })}</Notice>;
  return (
    <div className="grid h-full place-items-center overflow-auto rounded-md bg-surface-2 p-2">
      <img
        src={url}
        alt={intl.formatMessage({ id: "preview.image.alt" })}
        onError={fail}
        className="max-h-full max-w-full object-contain"
      />
    </div>
  );
}
