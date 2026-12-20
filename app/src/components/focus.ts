// SPDX-License-Identifier: GPL-3.0-or-later

/**
 * Gives `el` the focus if it was lost: the element that had it went away (a button for a
 * selection that is gone) or was disabled. Never takes it from anything else (K-8.5).
 */
export function rescueFocus(el: HTMLElement | null | undefined) {
  if (el && focusLost()) el.focus();
}

/** Nothing has the focus, or what has it can't keep it: the browser drops the focus from a
 * disabled control, but only at its next rendering, after React's effects have run. */
function focusLost(): boolean {
  const active = document.activeElement;
  return !active || active === document.body || !active.isConnected || active.matches(":disabled");
}
