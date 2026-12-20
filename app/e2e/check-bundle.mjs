#!/usr/bin/env node
// SPDX-License-Identifier: GPL-3.0-or-later
//
// Proves the e2e IPC fake is only in the e2e build (K-8.7): `absent` fails if any file of the
// built bundle has the fake's marker, `present` fails if none has it (so the check can't pass by
// looking for the wrong thing).
//
//   node e2e/check-bundle.mjs dist absent
//   node e2e/check-bundle.mjs e2e/.dist present
import { readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";

// The same string as FAKE_MARKER in e2e/fake/world.ts.
const MARKER = "kipple-e2e-fake";
const [dir, expect] = process.argv.slice(2);
if (!dir || !["absent", "present"].includes(expect)) {
  console.error("usage: check-bundle.mjs <dir> absent|present");
  process.exit(2);
}

const files = readdirSync(dir, { recursive: true, withFileTypes: true }).filter((f) => f.isFile());
if (files.length === 0) {
  console.error(`check-bundle: ${dir} is empty: build first`);
  process.exit(1);
}
const hits = files.map((f) => join(f.parentPath, f.name)).filter((path) => readFileSync(path).includes(MARKER));
if (expect === "absent" && hits.length > 0) {
  console.error(`check-bundle: the e2e IPC fake is in the production bundle:\n  ${hits.join("\n  ")}`);
  process.exit(1);
}
if (expect === "present" && hits.length === 0) {
  console.error(`check-bundle: no file in ${dir} has the e2e fake: was it built with --mode e2e?`);
  process.exit(1);
}
console.log(`check-bundle: e2e fake ${expect} in ${dir} (${files.length} files checked)`);
