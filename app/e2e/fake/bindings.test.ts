// SPDX-License-Identifier: GPL-3.0-or-later
// The fake calls a handler with the IPC args object's values as positional parameters, and finds
// it by the camelCase of the command name. Both rely on how the bindings are generated: check it.
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";

import { commands } from "../../src/bindings";
import { camel } from "./handlers";

// A path, not a URL: under jsdom `URL` is not Node's.
const source = readFileSync(join(dirname(fileURLToPath(import.meta.url)), "../../src/bindings/index.ts"), "utf8");
const invokes = [...source.matchAll(/__TAURI_INVOKE(?:<[^>]*>)?\("(\w+)"(?:, \{ ([\w, ]+) \})?\)/g)].map((m) => ({
  command: m[1]!,
  args: m[2]?.split(", ") ?? [],
}));

describe("the e2e fake's view of the bindings", () => {
  it("finds every command by the camelCase of its IPC name", () => {
    expect(invokes.map((i) => camel(i.command)).sort()).toEqual(Object.keys(commands).sort());
  });

  it("gets every parameter, in order, as the args object's keys", () => {
    for (const { command, args } of invokes) {
      const fn = commands[camel(command) as keyof typeof commands];
      const params = /^\(([^)]*)\)/.exec(fn.toString())![1]!.split(",").map((p) => p.trim()).filter(Boolean);
      expect(params, command).toEqual(args);
    }
  });
});
