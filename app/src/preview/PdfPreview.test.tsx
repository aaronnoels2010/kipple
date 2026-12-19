// SPDX-License-Identifier: GPL-3.0-or-later
import { readFileSync } from "node:fs";
import { join } from "node:path";

import { render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

import { I18nProvider } from "../i18n/I18nProvider";

const getDocument = vi.hoisted(() => vi.fn());
vi.mock("pdfjs-dist/legacy/build/pdf.mjs", () => ({ GlobalWorkerOptions: {}, getDocument }));
vi.mock("pdfjs-dist/legacy/build/pdf.worker.min.mjs?url", () => ({ default: "/worker.js" }));

import { MAX_PDF_BYTES, PDF_OPTIONS, PdfPreview } from "./PdfPreview";

function renderPdf(props: Partial<Parameters<typeof PdfPreview>[0]> = {}) {
  return render(
    <I18nProvider>
      <PdfPreview url="kipple-preview://localhost/abc" size={1000} {...props} />
    </I18nProvider>,
  );
}

describe("PdfPreview", () => {
  afterEach(() => vi.unstubAllGlobals());

  it("pins pdf.js exactly, at a version past CVE-2024-4367 (4.2.67)", () => {
    const manifest = JSON.parse(readFileSync(join(process.cwd(), "package.json"), "utf8"));
    const version: string = manifest.dependencies["pdfjs-dist"];
    expect(version).toMatch(/^\d+\.\d+\.\d+$/); // no ^ or ~
    const [major, minor, patch] = version.split(".").map(Number) as [number, number, number];
    expect(major > 4 || (major === 4 && (minor > 2 || (minor === 2 && patch >= 67)))).toBe(true);
  });

  it("opens documents with eval and WebAssembly off, reading ranges by URL instead of loading them whole", async () => {
    const fetchMock = vi.fn();
    vi.stubGlobal("fetch", fetchMock);
    const destroy = vi.fn();
    getDocument.mockReturnValue({
      promise: Promise.resolve({ numPages: 3, getPage: () => new Promise(() => {}) }),
      destroy,
    });
    const onMeta = vi.fn();
    renderPdf({ onMeta });
    await waitFor(() => expect(onMeta).toHaveBeenCalledWith({ pages: 3 }));
    const options = getDocument.mock.calls[0]![0];
    expect(options).toMatchObject({ isEvalSupported: false, enableXfa: false, useWasm: false });
    expect(options).toMatchObject({ url: "kipple-preview://localhost/abc", disableAutoFetch: true, disableStream: true });
    expect(options.data).toBeUndefined();
    expect(fetchMock).not.toHaveBeenCalled(); // the page never holds the whole file
    expect(screen.getByRole("region", { name: "PDF pages" })).toBeInTheDocument();
    expect(PDF_OPTIONS.isEvalSupported).toBe(false);
  });

  it("falls back when the PDF can't be opened", async () => {
    getDocument.mockReturnValue({ promise: Promise.reject(new Error("bad pdf")), destroy: vi.fn() });
    const onOpenDefault = vi.fn();
    renderPdf({ onOpenDefault });
    expect(await screen.findByText("This PDF can't be shown here.")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Open in default app" })).toBeInTheDocument();
  });

  it("doesn't load a huge PDF into memory", () => {
    const fetchMock = vi.fn();
    vi.stubGlobal("fetch", fetchMock);
    renderPdf({ size: MAX_PDF_BYTES + 1, onOpenDefault: () => {} });
    expect(screen.getByText("This file is too large to preview here.")).toBeInTheDocument();
    expect(fetchMock).not.toHaveBeenCalled();
  });
});
