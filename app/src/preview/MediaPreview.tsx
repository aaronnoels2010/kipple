// SPDX-License-Identifier: GPL-3.0-or-later
// Video and audio through the webview's own players. Which codecs play depends on the webview
// and the OS (WebKitGTK needs GStreamer plugins, spike S5): when playback fails, the way out is
// "open in default app". The duration is reported so it can be cached in meta_json (K-3.4).
import { useEffect, useState } from "react";
import { useIntl } from "react-intl";

import { Notice } from "./Notice";
import type { PreviewMeta } from "./PreviewPane";

export function MediaPreview({
  url,
  kind,
  onMeta,
  onOpenDefault,
}: {
  url: string;
  kind: "video" | "audio";
  onMeta?: (meta: PreviewMeta) => void;
  onOpenDefault?: () => void;
}) {
  const intl = useIntl();
  const [failed, setFailed] = useState(false);
  useEffect(() => setFailed(false), [url]);
  if (failed)
    return (
      <Notice onOpenDefault={onOpenDefault}>
        {intl.formatMessage({ id: kind === "video" ? "preview.video.unsupported" : "preview.audio.unsupported" })}
      </Notice>
    );
  const common = {
    src: url,
    controls: true,
    preload: "metadata" as const,
    onError: () => setFailed(true),
    onLoadedMetadata: (e: { currentTarget: HTMLMediaElement }) => {
      const seconds = e.currentTarget.duration;
      if (Number.isFinite(seconds)) onMeta?.({ durationSeconds: Math.round(seconds) });
    },
  };
  return kind === "video" ? (
    <div className="grid h-full place-items-center rounded-md bg-surface-2">
      <video {...common} aria-label={intl.formatMessage({ id: "preview.video.label" })} className="max-h-full max-w-full" />
    </div>
  ) : (
    <div className="grid h-full place-items-center rounded-md bg-surface-2 p-4">
      <audio {...common} aria-label={intl.formatMessage({ id: "preview.audio.label" })} className="w-full max-w-md" />
    </div>
  );
}
