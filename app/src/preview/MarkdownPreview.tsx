// SPDX-License-Identifier: GPL-3.0-or-later
// Markdown without raw HTML (ARCHITECTURE §10): react-markdown builds React elements and has no
// raw-HTML plugin here, so `<script>` and friends are dropped (`skipHtml`). Links and images
// are shown as plain text: a click must never navigate, and nothing may fetch a remote picture.
import ReactMarkdown from "react-markdown";
import { FormattedMessage, useIntl } from "react-intl";

import { ExcerptView } from "./TextPreview";

const MARKDOWN_BYTES = 256 * 1024;

export function MarkdownPreview({ url, onOpenDefault }: { url: string; onOpenDefault?: () => void }) {
  const intl = useIntl();
  return (
    <ExcerptView url={url} maxBytes={MARKDOWN_BYTES} onOpenDefault={onOpenDefault}>
      {(excerpt) => (
        <div className="grid h-full min-h-0 grid-rows-[1fr_auto] gap-2">
          <article
            tabIndex={0}
            role="region"
            aria-label={intl.formatMessage({ id: "preview.markdown.label" })}
            className="min-h-0 overflow-auto rounded-md border border-border bg-surface p-4 leading-relaxed focus-visible:outline-2 focus-visible:outline-focus [&_blockquote]:border-l-2 [&_blockquote]:border-border-strong [&_blockquote]:pl-3 [&_blockquote]:text-muted [&_code]:rounded-xs [&_code]:bg-surface-2 [&_code]:px-1 [&_code]:font-mono [&_h1]:mb-2 [&_h1]:font-display [&_h1]:text-xl [&_h1]:font-semibold [&_h2]:mb-2 [&_h2]:mt-4 [&_h2]:text-lg [&_h2]:font-semibold [&_h3]:mt-3 [&_h3]:font-semibold [&_li]:ml-5 [&_ol]:list-decimal [&_p]:my-2 [&_pre]:overflow-auto [&_pre]:rounded-md [&_pre]:bg-surface-2 [&_pre]:p-3 [&_ul]:list-disc"
          >
            <ReactMarkdown
              skipHtml
              components={{
                a: ({ children }) => <span className="underline">{children}</span>,
                img: ({ alt }) => <span>{alt}</span>,
              }}
            >
              {excerpt.text}
            </ReactMarkdown>
          </article>
          {excerpt.truncated && (
            <p className="text-sm text-muted">
              <FormattedMessage id="preview.text.truncated" values={{ kb: MARKDOWN_BYTES / 1024 }} />
            </p>
          )}
        </div>
      )}
    </ExcerptView>
  );
}
