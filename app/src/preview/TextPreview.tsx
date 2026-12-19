// SPDX-License-Identifier: GPL-3.0-or-later
// Text, source and also HTML/XML: always shown as text, never rendered (ARCHITECTURE §10).
import { type ReactNode, useEffect, useState } from "react";
import { FormattedMessage, useIntl } from "react-intl";

import { CodeView } from "./CodeView";
import { type Excerpt, fetchExcerpt } from "./excerpt";
import { Notice } from "./Notice";

/** How much of a file is read for text and code: the first 64 KB. */
export const TEXT_BYTES = 64 * 1024;

/** Fetches the start of the file, once per URL. `undefined` while loading, `null` if it failed. */
export function useExcerpt(url: string, maxBytes: number): Excerpt | null | undefined {
  const [excerpt, setExcerpt] = useState<Excerpt | null>();
  useEffect(() => {
    const controller = new AbortController();
    setExcerpt(undefined);
    fetchExcerpt(url, maxBytes, controller.signal)
      .then(setExcerpt)
      .catch(() => !controller.signal.aborted && setExcerpt(null));
    return () => controller.abort();
  }, [url, maxBytes]);
  return excerpt;
}

/** Loads the start of a file and shows `children(excerpt)`, or the loading, unreadable and empty
 * states every text-like renderer shares. */
export function ExcerptView({
  url,
  maxBytes,
  onOpenDefault,
  children,
}: {
  url: string;
  maxBytes: number;
  onOpenDefault?: () => void;
  children: (excerpt: Excerpt) => ReactNode;
}) {
  const intl = useIntl();
  const excerpt = useExcerpt(url, maxBytes);
  if (excerpt === undefined) return <Notice>{intl.formatMessage({ id: "preview.loading" })}</Notice>;
  if (excerpt === null)
    return <Notice onOpenDefault={onOpenDefault}>{intl.formatMessage({ id: "preview.error.unreadable" })}</Notice>;
  if (excerpt.text.trim() === "") return <Notice>{intl.formatMessage({ id: "preview.empty" })}</Notice>;
  return <>{children(excerpt)}</>;
}

export function TextPreview({ url, onOpenDefault }: { url: string; onOpenDefault?: () => void }) {
  const intl = useIntl();
  return (
    <ExcerptView url={url} maxBytes={TEXT_BYTES} onOpenDefault={onOpenDefault}>
      {(excerpt) => (
        <div className="grid h-full min-h-0 grid-rows-[1fr_auto] gap-2">
          <CodeView text={excerpt.text} label={intl.formatMessage({ id: "preview.text.label" })} />
          {excerpt.truncated && (
            <p className="text-sm text-muted">
              <FormattedMessage id="preview.text.truncated" values={{ kb: TEXT_BYTES / 1024 }} />
            </p>
          )}
        </div>
      )}
    </ExcerptView>
  );
}
