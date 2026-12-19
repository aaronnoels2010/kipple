// SPDX-License-Identifier: GPL-3.0-or-later
import { describe, expect, it } from "vitest";

import { formatDuration } from "./MetadataPanel";

describe("formatDuration", () => {
  it("shows minutes and seconds, and hours when there are some", () => {
    expect(formatDuration(0)).toBe("0:00");
    expect(formatDuration(93)).toBe("1:33");
    expect(formatDuration(3725)).toBe("1:02:05");
    expect(formatDuration(-4)).toBe("0:00");
  });
});
