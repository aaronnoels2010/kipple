// SPDX-License-Identifier: GPL-3.0-or-later

/** Stops listening to a Tauri event once the listener is registered (outside Tauri, in a test
 * without a mock, registering fails and there is nothing to stop). */
export function unlistenLater(stop: Promise<() => void>): void {
  void stop.then((unlisten) => unlisten()).catch(() => {});
}
