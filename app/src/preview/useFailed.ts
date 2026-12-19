// SPDX-License-Identifier: GPL-3.0-or-later
import { useEffect, useState } from "react";

/** "Did loading `url` fail?", reset when the URL changes. For <img>, <video> and <audio>, whose
 * only signal is an `error` event. */
export function useFailed(url: string): [boolean, () => void] {
  const [failed, setFailed] = useState(false);
  useEffect(() => setFailed(false), [url]);
  return [failed, () => setFailed(true)];
}
