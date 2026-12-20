// SPDX-License-Identifier: GPL-3.0-or-later
// Keyboard-only helpers for the K-8.5 walkthroughs: Tab until something has the focus, checking
// that every stop on the way shows the focus ring, and that focus is never lost to the page.
import type { Locator, Page } from "@playwright/test";

import { expect } from "./app";

/** What has the focus, and whether it shows the focus ring (`:focus-visible`, DESIGN.md §3). */
export function focusState(page: Page) {
  return page.evaluate(async () => {
    const el = document.activeElement as HTMLElement | null;
    if (!el || el === document.body) return { lost: true, label: "<body>", ring: false, detail: "" };
    const probe = document.createElement("span");
    probe.style.color = "var(--focus)";
    document.body.append(probe);
    const focus = getComputedStyle(probe).color;
    probe.remove();
    const style = getComputedStyle(el);
    const ring =
      el.matches(":focus-visible") && style.outlineStyle !== "none" && Number.parseFloat(style.outlineWidth) >= 2 && style.outlineColor === focus;
    const label = `${el.tagName.toLowerCase()}${el.getAttribute("role") ? `[role=${el.getAttribute("role")}]` : ""} "${(el.getAttribute("aria-label") ?? el.textContent ?? "").trim().slice(0, 40)}"`;
    return { lost: false, label, ring, detail: `${style.outlineStyle} ${style.outlineWidth} ${style.outlineColor} (focus ${focus})` };
  });
}

/**
 * Switches transitions off: the controls fade their ring in, and headless WebKit doesn't run the
 * transitions of a page in the background (parallel workers), so the ring would be read half-way.
 */
export async function noTransitions(page: Page) {
  await page.addInitScript(() => {
    document.addEventListener("DOMContentLoaded", () => {
      const style = document.createElement("style");
      style.textContent = "*, *::before, *::after { transition: none !important; }";
      document.head.append(style);
    });
  });
}

/** The app's shortcut modifier: Cmd where the user agent is macOS's (Desktop Safari), else Ctrl. */
export function mod(page: Page) {
  return page.context().browser()?.browserType().name() === "webkit" ? "Meta" : "Control";
}

/** The focused element has a visible, 2 px focus-colour ring. */
export async function expectRing(page: Page) {
  const state = await focusState(page);
  expect(state.lost, "focus was lost to the page").toBe(false);
  expect(state.ring, `no focus ring on ${state.label}: ${state.detail}`).toBe(true);
}

/**
 * The key that moves to the next control. WebKit on macOS (Safari, and the app's WKWebView) only
 * tabs to text fields and lists unless the system's "Keyboard navigation" is on; Option+Tab
 * reaches every control, as that setting does.
 */
function tabKey(page: Page, back: boolean) {
  const webkit = page.context().browser()?.browserType().name() === "webkit";
  return `${webkit ? "Alt+" : ""}${back ? "Shift+" : ""}Tab`;
}

/** Presses Tab (Option+Tab in WebKit), Shift+Tab with `back`. */
export async function pressTab(page: Page, back = false) {
  await page.keyboard.press(tabKey(page, back));
}

/**
 * Presses Tab (or Shift+Tab) until `target` has the focus, at most `max` times. Every stop on
 * the way must show the focus ring; never reaching `target` means it isn't reachable, or a trap.
 */
export async function tabTo(page: Page, target: Locator, { max = 40, back = false } = {}) {
  const stops: string[] = [];
  for (let i = 0; i < max; i++) {
    await pressTab(page, back);
    const state = await focusState(page);
    stops.push(state.label);
    // Leaving the document (past the last stop) is allowed: the browser wraps around.
    if (state.lost) continue;
    await expectRing(page);
    if (await target.evaluate((el) => el === document.activeElement)) return stops;
  }
  throw new Error(`Tab never reached the target in ${max} presses: ${stops.join(" → ")}`);
}

/**
 * Tab and Shift+Tab stay inside `dialog` (a modal's focus trap) and every stop shows the ring.
 * In WebKit that is Option+Tab, which `Modal` loops itself (Radix's trap only loops a plain Tab).
 */
export async function expectTrapped(page: Page, dialog: Locator, presses = 6) {
  for (const back of [false, true]) {
    for (let i = 0; i < presses; i++) {
      await pressTab(page, back);
      await expectRing(page);
      expect(await dialog.evaluate((el) => el.contains(document.activeElement)), `${back ? "Shift+Tab" : "Tab"} left the dialog`).toBe(true);
    }
  }
}
