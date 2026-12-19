// SPDX-License-Identifier: GPL-3.0-or-later
import { afterEach, describe, expect, it, vi } from "vitest";

import { fetchExcerpt } from "./excerpt";

function respond(body: Uint8Array, headers: Record<string, string>, status = 206) {
  const fetchMock = vi.fn(async () => new Response(body.slice().buffer, { status, headers }));
  vi.stubGlobal("fetch", fetchMock);
  return fetchMock;
}

describe("fetchExcerpt", () => {
  afterEach(() => vi.unstubAllGlobals());

  it("asks for the first bytes only, as a Range, with no credentials of its own", async () => {
    const fetchMock = respond(new TextEncoder().encode("hello"), { "Content-Range": "bytes 0-4/5" });
    const excerpt = await fetchExcerpt("kipple-preview://localhost/abc", 100);
    expect(excerpt).toEqual({ text: "hello", truncated: false });
    expect(fetchMock).toHaveBeenCalledWith("kipple-preview://localhost/abc", {
      headers: { Range: "bytes=0-99" },
      signal: undefined,
    });
  });

  it("says when the file goes on", async () => {
    respond(new TextEncoder().encode("hello"), { "Content-Range": "bytes 0-4/5000" });
    expect((await fetchExcerpt("u", 5)).truncated).toBe(true);
  });

  it("cuts a server that ignores Range, and doesn't show half a character", async () => {
    // "é" is two bytes: a limit of 2 cuts "é" + first byte of the next "é".
    respond(new TextEncoder().encode("éé"), { "Content-Length": "4" }, 200);
    expect(await fetchExcerpt("u", 3)).toEqual({ text: "é", truncated: true });
  });

  it("fails on a refusal", async () => {
    respond(new Uint8Array(), {}, 403);
    await expect(fetchExcerpt("u", 10)).rejects.toThrow();
  });
});
