// SPDX-License-Identifier: GPL-3.0-or-later
// The preview of one Item (K-3.3): asks the backend for a token URL (`preview.open`) and shows
// the renderer for the kind it names. Files are untrusted, so every renderer is passive: SVG
// only through <img>, HTML as text, Markdown without raw HTML, pdf.js without eval.
import { useIntl } from "react-intl";

import { CsvPreview } from "./CsvPreview";
import { ImagePreview } from "./ImagePreview";
import { MarkdownPreview } from "./MarkdownPreview";
import { MediaPreview } from "./MediaPreview";
import { Notice } from "./Notice";
import { PdfPreview } from "./PdfPreview";
import { TextPreview } from "./TextPreview";
import { usePreview } from "./usePreview";

/** What a renderer learned while showing the file: cached into `meta_json` by K-3.4. */
export interface PreviewMeta {
  pages?: number;
  durationSeconds?: number;
}

/** Backend refusal codes (ADR-0004) → messages. */
const ERRORS: Record<string, string> = {
  preview_not_found: "preview.error.notFound",
  preview_not_a_file: "preview.error.notAFile",
  preview_placeholder: "preview.error.placeholder",
  preview_protected: "preview.error.protected",
  preview_excluded: "preview.error.excluded",
  preview_offline: "preview.error.offline",
  preview_unsupported: "preview.error.unsupported",
  preview_unreadable: "preview.error.unreadable",
  preview_link: "preview.error.link",
  preview_outside_location: "preview.error.outside",
  preview_busy: "preview.error.busy",
};

/** For these there is nothing to open: the file is gone or its drive is away. */
const NO_OPEN = new Set(["preview_not_found", "preview_offline"]);

export function PreviewPane(props: {
  itemId: number;
  /** `url` is the preview URL: it proves to the backend that this Item was previewed. */
  onMeta?: (meta: PreviewMeta, url: string) => void;
  /** `items.open` for this Item; offered whenever a preview can't be shown. */
  onOpenDefault?: () => void;
}) {
  const intl = useIntl();
  return (
    <section aria-label={intl.formatMessage({ id: "preview.label" })} className="h-full min-h-0">
      <PreviewBody {...props} />
    </section>
  );
}

function PreviewBody({
  itemId,
  onMeta,
  onOpenDefault,
}: {
  itemId: number;
  /** `url` is the preview URL: it proves to the backend that this Item was previewed. */
  onMeta?: (meta: PreviewMeta, url: string) => void;
  /** `items.open` for this Item; offered whenever a preview can't be shown. */
  onOpenDefault?: () => void;
}) {
  const intl = useIntl();
  const state = usePreview(itemId);
  if (state.status === "loading") return <Notice>{intl.formatMessage({ id: "preview.loading" })}</Notice>;
  if (state.status === "error") {
    const { code } = state.error;
    return (
      <Notice onOpenDefault={NO_OPEN.has(code) ? undefined : onOpenDefault}>
        {intl.formatMessage({ id: ERRORS[code] ?? "preview.error.unknown" })}
      </Notice>
    );
  }
  const { url, kind } = state.opened;
  const size = state.opened.size ?? 0;
  const report = onMeta && ((meta: PreviewMeta) => onMeta(meta, url));
  switch (kind) {
    case "image":
      return <ImagePreview url={url} onOpenDefault={onOpenDefault} />;
    case "video":
    case "audio":
      return <MediaPreview url={url} kind={kind} onMeta={report} onOpenDefault={onOpenDefault} />;
    case "pdf":
      return <PdfPreview url={url} size={size} onMeta={report} onOpenDefault={onOpenDefault} />;
    case "markdown":
      return <MarkdownPreview url={url} onOpenDefault={onOpenDefault} />;
    case "csv":
      return <CsvPreview url={url} onOpenDefault={onOpenDefault} />;
    case "text":
      return <TextPreview url={url} onOpenDefault={onOpenDefault} />;
    default:
      return <Notice onOpenDefault={onOpenDefault}>{intl.formatMessage({ id: "preview.error.unsupported" })}</Notice>;
  }
}
