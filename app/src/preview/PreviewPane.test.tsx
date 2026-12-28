// SPDX-License-Identifier: GPL-3.0-or-later
import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

import type { PreviewOpened } from "../bindings";
import { I18nProvider } from "../i18n/I18nProvider";
import { PreviewPane } from "./PreviewPane";

// CodeMirror needs layout APIs jsdom doesn't have; its own behaviour isn't what is tested here.
vi.mock("./CodeView", () => ({
  CodeView: ({ text }: { text: string }) => <pre data-testid="code">{text}</pre>,
}));
// pdf.js has its own test (PdfPreview.test.tsx).
vi.mock("./PdfPreview", () => ({ PdfPreview: () => <div data-testid="pdf" /> }));

const URL = "kipple-preview://localhost/0123456789abcdef0123456789abcdef";

function opened(kind: string, extra: Partial<PreviewOpened> = {}): PreviewOpened {
  return { url: URL, kind, mime: "x/y", size: 10, ...extra };
}

/** A fake backend: `preview_open` answers with `result`; every call is recorded. */
function backend(result: PreviewOpened | { error: string }) {
  const calls: [string, unknown][] = [];
  mockIPC((cmd, args) => {
    calls.push([cmd, args]);
    if (cmd === "get_locale") return "en-US";
    if (cmd === "preview_open") {
      if ("error" in result) throw { code: result.error, params: {} };
      return result;
    }
    return null;
  });
  return calls;
}

function fetchReturning(text: string, total = text.length) {
  const fetchMock = vi.fn(
    async () =>
      new Response(new TextEncoder().encode(text), {
        status: 206,
        headers: { "Content-Range": `bytes 0-${text.length - 1}/${total}` },
      }),
  );
  vi.stubGlobal("fetch", fetchMock);
  return fetchMock;
}

function renderPane(props: Partial<Parameters<typeof PreviewPane>[0]> = {}) {
  return render(
    <I18nProvider>
      <PreviewPane itemId={5} {...props} />
    </I18nProvider>,
  );
}

describe("PreviewPane", () => {
  afterEach(() => {
    clearMocks();
    vi.unstubAllGlobals();
  });

  it("sends only the item ID to the backend, never a path", async () => {
    const calls = backend(opened("image"));
    renderPane();
    await screen.findByRole("img");
    expect(calls.filter(([c]) => c === "preview_open")).toEqual([["preview_open", { itemId: 5 }]]);
  });

  it("shows an image through <img>, and an SVG too: never inline, so its scripts can't run", async () => {
    backend(opened("image", { mime: "image/svg+xml" }));
    const { container } = renderPane();
    const img = await screen.findByRole("img");
    expect(img).toHaveAttribute("src", URL);
    expect(container.querySelector("svg, object, iframe, embed")).toBeNull();
  });

  it("offers 'open in default app' when an image can't be shown", async () => {
    backend(opened("image"));
    const onOpenDefault = vi.fn();
    renderPane({ onOpenDefault });
    // The pane can re-render and swap its <img> after it first appears (seen on a slow Windows
    // runner); an error fired on the old element is lost, so fire on the current one until it lands.
    await waitFor(() => {
      const img = screen.queryByRole("img");
      if (img) fireEvent.error(img);
      expect(screen.getByText("This image can't be shown here.")).toBeInTheDocument();
    });
    fireEvent.click(screen.getByRole("button", { name: "Open in default app" }));
    expect(onOpenDefault).toHaveBeenCalledOnce();
  });

  it("falls back when a video can't be played (codecs depend on the webview)", async () => {
    backend(opened("video"));
    const onOpenDefault = vi.fn();
    const { container } = renderPane({ onOpenDefault });
    // On the current element until it lands, as for the image above.
    await waitFor(() => {
      const video = container.querySelector("video");
      if (video) fireEvent.error(video);
      expect(screen.getByText("This video can't be played here.")).toBeInTheDocument();
    });
    fireEvent.click(screen.getByRole("button", { name: "Open in default app" }));
    expect(onOpenDefault).toHaveBeenCalledOnce();
  });

  it("reports a media duration for the metadata cache", async () => {
    backend(opened("audio"));
    const onMeta = vi.fn();
    const { container } = renderPane({ onMeta });
    await waitFor(() => {
      const audio = container.querySelector("audio");
      if (audio) {
        Object.defineProperty(audio, "duration", { value: 61.4, configurable: true });
        fireEvent.loadedMetadata(audio);
      }
      expect(onMeta).toHaveBeenCalledWith({ durationSeconds: 61 }, URL);
    });
  });

  it("shows the start of a text file as read-only code, asking for the first KB only", async () => {
    backend(opened("text"));
    const fetchMock = fetchReturning("fn main() {}\n", 500_000);
    renderPane();
    expect((await screen.findByTestId("code")).textContent).toBe("fn main() {}\n");
    expect(fetchMock).toHaveBeenCalledWith(URL, expect.objectContaining({ headers: { Range: "bytes=0-65535" } }));
    expect(screen.getByText("Showing the first 64 KB of this file.")).toBeInTheDocument();
  });

  it("shows HTML as text, never as a page", async () => {
    backend(opened("text", { mime: "text/plain; charset=utf-8" }));
    fetchReturning('<script>alert(1)</script><img src="x" onerror="alert(2)">');
    const { container } = renderPane();
    expect((await screen.findByTestId("code")).textContent).toContain("<script>");
    expect(container.querySelector("script, img")).toBeNull();
  });

  it("renders Markdown without raw HTML, and links and images are plain text", async () => {
    backend(opened("markdown"));
    fetchReturning(
      [
        "# Title",
        "",
        "Some **bold** text and a [link](https://example.com/phish).",
        "",
        "<script>alert(1)</script>",
        '<img src="https://example.com/x.png" onerror="alert(2)">',
        "",
        "![remote](https://example.com/pixel.png)",
      ].join("\n"),
    );
    const { container } = renderPane();
    expect(await screen.findByRole("heading", { name: "Title" })).toBeInTheDocument();
    expect(container.querySelector("strong")?.textContent).toBe("bold");
    expect(container.querySelector("script, img, a, iframe, [onerror]")).toBeNull();
    expect(container.textContent).not.toContain("alert(1)");
    expect(screen.getByText("link")).toBeInTheDocument();
  });

  it("is a labelled region, and says when text, Markdown or a table is cut short", async () => {
    backend(opened("markdown"));
    fetchReturning("# Title", 900_000);
    renderPane();
    expect(screen.getByRole("region", { name: "Preview" })).toBeInTheDocument();
    expect(await screen.findByRole("region", { name: "Markdown preview" })).toBeInTheDocument();
    expect(screen.getByText("Showing the first 256 KB of this file.")).toBeInTheDocument();
  });

  it("says an empty file is empty, not unreadable (the backend answers 200 with nothing)", async () => {
    backend(opened("text", { size: 0 }));
    vi.stubGlobal("fetch", vi.fn(async () => new Response(new Uint8Array(), { status: 200 })));
    renderPane();
    expect(await screen.findByText("This file is empty.")).toBeInTheDocument();
  });

  it("shows the first rows of a CSV as a table", async () => {
    backend(opened("csv"));
    fetchReturning('name,city\n"Smith, J",Ghent\nLee,Oslo\n');
    renderPane();
    expect(await screen.findByRole("columnheader", { name: "city" })).toBeInTheDocument();
    expect(screen.getByRole("cell", { name: "Smith, J" })).toBeInTheDocument();
    expect(screen.getAllByRole("row")).toHaveLength(3);
  });

  it("says so when a cloud placeholder is refused, and still offers a way out", async () => {
    backend({ error: "preview_placeholder" });
    renderPane({ onOpenDefault: () => {} });
    expect(await screen.findByText(/stored online only/)).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Open in default app" })).toBeInTheDocument();
  });

  it("offers nothing to open for a missing file or an offline drive", async () => {
    backend({ error: "preview_offline" });
    renderPane({ onOpenDefault: () => {} });
    expect(await screen.findByText(/isn't connected/)).toBeInTheDocument();
    expect(screen.queryByRole("button")).toBeNull();
  });

  it("explains a code it doesn't know", async () => {
    backend({ error: "something_new" });
    renderPane();
    expect(await screen.findByText("This file can't be previewed.")).toBeInTheDocument();
  });
});
