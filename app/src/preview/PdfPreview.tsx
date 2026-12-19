// SPDX-License-Identifier: GPL-3.0-or-later
// PDF through pdf.js, pinned at an exact version (≥ 4.2.67, CVE-2024-4367: arbitrary JavaScript
// through font handling). Version 6.x has no eval-based code path at all; `isEvalSupported: false`
// is still passed, so a downgrade can't turn it on. The "legacy" build runs on the older WebKit
// that macOS 11 ships. Pages are drawn on canvases as they scroll into view, nothing is run
// from the document, and WebAssembly is off (the CSP has no 'wasm-unsafe-eval').
import * as pdfjs from "pdfjs-dist/legacy/build/pdf.mjs";
import workerUrl from "pdfjs-dist/legacy/build/pdf.worker.min.mjs?url";
import { useEffect, useRef, useState } from "react";
import { FormattedMessage, useIntl } from "react-intl";

import { Notice } from "./Notice";
import type { PreviewMeta } from "./PreviewPane";

pdfjs.GlobalWorkerOptions.workerSrc = workerUrl;

/** PDFs larger than this are not previewed. pdf.js reads the file in ranges, so this is a
 * limit on work, not on memory. */
export const MAX_PDF_BYTES = 512 * 1024 * 1024;

/** The options every document is opened with. */
export const PDF_OPTIONS = {
  isEvalSupported: false,
  enableXfa: false,
  useWasm: false,
  // Fonts the PDF doesn't embed come from the OS; nothing is fetched from anywhere else.
  useSystemFonts: true,
  // Read the file in ranges through the preview URL, as pdf.js needs it, instead of loading it
  // whole: no streaming (the scheme answers ranges), no background fetch of pages not shown.
  disableStream: true,
  disableAutoFetch: true,
  rangeChunkSize: 1024 * 1024,
} as const;

function Page({ doc, number, total }: { doc: pdfjs.PDFDocumentProxy; number: number; total: number }) {
  const canvas = useRef<HTMLCanvasElement>(null);
  const box = useRef<HTMLDivElement>(null);
  const [visible, setVisible] = useState(typeof IntersectionObserver === "undefined" && number === 1);
  useEffect(() => {
    const element = box.current;
    if (!element || typeof IntersectionObserver === "undefined") return;
    const observer = new IntersectionObserver((entries) => entries.some((e) => e.isIntersecting) && setVisible(true), {
      rootMargin: "400px",
    });
    observer.observe(element);
    return () => observer.disconnect();
  }, []);
  useEffect(() => {
    if (!visible) return;
    let task: pdfjs.RenderTask | undefined;
    let cancelled = false;
    void doc.getPage(number).then((page) => {
      const target = canvas.current;
      if (cancelled || !target) return;
      const width = box.current?.clientWidth || 600;
      const base = page.getViewport({ scale: 1 });
      const ratio = window.devicePixelRatio || 1;
      const viewport = page.getViewport({ scale: (width / base.width) * ratio });
      target.width = Math.floor(viewport.width);
      target.height = Math.floor(viewport.height);
      target.style.width = "100%";
      task = page.render({ canvas: target, viewport });
      task.promise.catch(() => {}); // a cancelled render rejects
    });
    return () => {
      cancelled = true;
      task?.cancel();
    };
  }, [doc, number, visible]);
  return (
    <div ref={box} className="mx-auto mb-3 max-w-3xl bg-surface shadow-1">
      <canvas ref={canvas} className="block w-full" />
      <p className="py-1 text-center text-xs text-muted">
        <FormattedMessage id="preview.pdf.page" values={{ page: number, total }} />
      </p>
    </div>
  );
}

export function PdfPreview({
  url,
  size,
  onMeta,
  onOpenDefault,
}: {
  url: string;
  size: number;
  onMeta?: (meta: PreviewMeta) => void;
  onOpenDefault?: () => void;
}) {
  const intl = useIntl();
  const [doc, setDoc] = useState<pdfjs.PDFDocumentProxy | null | undefined>();
  const tooLarge = size > MAX_PDF_BYTES;
  useEffect(() => {
    if (tooLarge) return;
    let cancelled = false;
    let task: pdfjs.PDFDocumentLoadingTask | undefined;
    setDoc(undefined);
    (async () => {
      task = pdfjs.getDocument({ ...PDF_OPTIONS, url });
      const opened = await task.promise;
      if (cancelled) return;
      setDoc(opened);
      onMeta?.({ pages: opened.numPages });
    })().catch(() => !cancelled && setDoc(null));
    return () => {
      cancelled = true;
      void task?.destroy();
    };
    // `onMeta` is a callback the caller may recreate: it must not reload the document.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [url, tooLarge]);

  if (tooLarge) return <Notice onOpenDefault={onOpenDefault}>{intl.formatMessage({ id: "preview.tooLarge" })}</Notice>;
  if (doc === undefined) return <Notice>{intl.formatMessage({ id: "preview.loading" })}</Notice>;
  if (doc === null)
    return <Notice onOpenDefault={onOpenDefault}>{intl.formatMessage({ id: "preview.pdf.failed" })}</Notice>;
  return (
    <div
      tabIndex={0}
      role="region"
      aria-label={intl.formatMessage({ id: "preview.pdf.label" })}
      className="h-full overflow-auto rounded-md bg-surface-2 p-3 focus-visible:outline-2 focus-visible:outline-focus"
    >
      {Array.from({ length: doc.numPages }, (_, i) => (
        <Page key={i} doc={doc} number={i + 1} total={doc.numPages} />
      ))}
    </div>
  );
}
