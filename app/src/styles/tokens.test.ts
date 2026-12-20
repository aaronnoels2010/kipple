// SPDX-License-Identifier: GPL-3.0-or-later
import { readFileSync } from "node:fs";

import { describe, expect, it } from "vitest";

// Read from disk: Vitest replaces CSS imports (even ?raw) with empty strings.
const read = (path: string) => readFileSync(new URL(path, import.meta.url), "utf8");
const appCss = read("./app.css");
const tokensCss = read("./tokens.css");
const designHtml = read("../../../docs/design.html");

/** Custom properties declared in the first `selector { … }` block, as name → value. */
function block(css: string, selector: string): Map<string, string> {
  const start = css.indexOf(`${selector} {`);
  if (start < 0) throw new Error(`missing ${selector}`);
  const body = css.slice(start, css.indexOf("}", start));
  return new Map([...body.matchAll(/(--[\w-]+):\s*([^;]+);/g)].map((m) => [m[1]!, m[2]!.trim()]));
}

/** WCAG 2.2 relative luminance of `#RRGGBB`. */
function luminance(hex: string): number {
  const [r, g, b] = [1, 3, 5].map((i) => {
    const c = Number.parseInt(hex.slice(i, i + 2), 16) / 255;
    return c <= 0.04045 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4;
  });
  return 0.2126 * r! + 0.7152 * g! + 0.0722 * b!;
}

function contrast(a: string, b: string): number {
  const [hi, lo] = [luminance(a), luminance(b)].sort((x, y) => y - x);
  return (hi! + 0.05) / (lo! + 0.05);
}

/** Text tokens on the backgrounds they sit on (DESIGN.md §3.3): each must reach AA, 4.5:1. */
const TEXT_PAIRS: [string, string[]][] = [
  ["--text", ["--bg", "--surface", "--surface-2", "--sidebar"]],
  ["--text-muted", ["--bg", "--surface", "--surface-2", "--sidebar"]],
  ["--text-faint", ["--bg", "--surface", "--surface-2", "--sidebar"]],
  ["--yolk-ink", ["--bg", "--surface", "--surface-2", "--yolk-soft"]],
  ["--comb", ["--bg", "--surface", "--surface-2", "--comb-soft"]],
  ["--sage", ["--bg", "--surface", "--surface-2", "--sage-soft"]],
  ["--amber", ["--bg", "--surface", "--surface-2", "--amber-soft"]],
  ["--sky", ["--bg", "--surface", "--surface-2", "--sky-soft"]],
  ["--on-yolk", ["--yolk"]],
  ["--on-comb", ["--comb"]],
];

describe("design tokens", () => {
  const light = block(tokensCss, ":root");
  const dark = block(tokensCss, ':root[data-theme="dark"]');

  it("defines the same tokens for light and dark", () => {
    expect([...dark.keys()].sort()).toEqual([...light.keys()].sort());
    expect(light.size).toBeGreaterThan(40);
  });

  it("matches the reviewed values in docs/design.html exactly", () => {
    expect(light).toEqual(block(designHtml, ":root, .theme-light"));
    expect(dark).toEqual(block(designHtml, '.theme-dark, :root[data-theme="dark"]'));
  });

  it("only maps tokens that exist into the Tailwind theme", () => {
    const used = [...appCss.matchAll(/var\((--[\w-]+)\)/g)].map((m) => m[1]!);
    expect(used.length).toBeGreaterThan(10);
    expect(used.filter((t) => !light.has(t))).toEqual([]);
  });

  it.each([
    ["light", light],
    ["dark", dark],
  ])("text tokens reach WCAG AA (4.5:1) on their backgrounds in %s", (_, theme) => {
    const failing = TEXT_PAIRS.flatMap(([fg, bgs]) =>
      bgs
        .map((bg) => ({ pair: `${fg} on ${bg}`, ratio: contrast(theme.get(fg)!, theme.get(bg)!) }))
        .filter((p) => p.ratio < 4.5),
    );
    expect(failing).toEqual([]);
  });

  it.each([
    ["light", light],
    ["dark", dark],
  ])("the focus ring and strong borders reach 3:1 (non-text) in %s", (_, theme) => {
    for (const bg of ["--bg", "--surface", "--surface-2"]) {
      expect(contrast(theme.get("--focus")!, theme.get(bg)!)).toBeGreaterThanOrEqual(3);
      expect(contrast(theme.get("--border-strong")!, theme.get(bg)!)).toBeGreaterThanOrEqual(3);
    }
  });

  it("never uses raw colours outside tokens.css", () => {
    expect(appCss).not.toMatch(/#[0-9a-fA-F]{3,8}\b|rgb\(|hsl\(/);
  });
});
