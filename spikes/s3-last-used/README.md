# Spike S3 (K-2.8): last-used signals

**Question:** can Kipple get "when did the user last open this file" from the OS fast enough, for a 100k-file Location, and how complete is it? (ARCHITECTURE §12, S3: Spotlight is slow, Windows Recent is incomplete.)

## Method

The `LastUsed` port (`kipple-platform`) asks the OS **once per folder** instead of once per file:

| OS | Signal (`last_used_source`) | How |
|---|---|---|
| macOS | `spotlight` | One `MDQuery` for `kMDItemLastUsedDate = *`, scoped to the Location folder. The index answers for the whole folder in one call. |
| Windows | `recent_items` | `.lnk` files in the Recent folder. The target is read from the shortcut's bytes (MS-SHLLINK LinkInfo), not through the shell. The time is the `.lnk` file's modified time. |
| Linux | `xbel`, `kde_recent` | `~/.local/share/recently-used.xbel` (`visited`, else `modified`) and KDE's `RecentDocuments/*.desktop` (`URL=`; the file's modified time). |

The enrich job calls the port once per slice (1024 Items) for the whole Location, matches Items by path, and keeps the newest time when several sources know a file. `kipple-cli bench` runs a **last-used phase**: after the scan phases it enriches the whole generated tree with the native ports and times the port apart.

```sh
cargo run -p kipple-cli --release -- bench --files 100000                      # port cost during enrich
cargo run -p kipple-cli --release -- bench --files 100000 --last-used-in ~     # + the port on one folder
```

Output keys: `enrich_ms`, `last_used_ms` (time inside the port over all calls), `last_used_calls`, `last_used_signals` (largest answer), `last_used_items` (Items that got a time), `last_used_dir_ms` and `last_used_dir_signals` (with `--last-used-in`).

Windows and Linux: **Actions → "Spike S3 · last-used benchmark" → Run workflow** (`.github/workflows/spike-last-used.yml`). It builds sample Recent lists (500 `.xbel` bookmarks and 200 KDE entries on Linux, 200 shortcuts on Windows) for a folder of empty files and times the port on that folder. The numbers are not in this report yet.

## Results (macOS 27.2.1, Apple M3 Max, release build, Spotlight on)

100k generated files (103,918 Items), the temp tree:

| Measure | Value |
|---|---|
| Enrich pass, all 100,001 files (sniff, origin, screenshot flag, last used) | 5.7 to 10.1 s over 6 runs |
| Port calls in the pass | 98 (one per slice) |
| Time inside the port, all calls | 113 to 168 ms (1.2 to 1.7 ms per call) |
| Signals found / Items with a last-used time | 0 / 0 |

The generated tree is in a temp folder that Spotlight doesn't index, and nobody opened its files, so this is the **cost of asking when the answer is empty**: about 2% of the pass.

The port on real folders, run with `--last-used-in`:

| Folder | Time | Signals |
|---|---|---|
| Home folder | 59 to 62 ms | 317 |
| `/` | 17 to 27 ms | 363 |

`mdfind -onlyin ~ 'kMDItemLastUsedDate = *'` finds the same 317 files, so the adapter agrees with Spotlight.

## Findings

- **Batched Spotlight is not slow.** One scoped query takes 17 to 62 ms for a few hundred answers and about 1.5 ms when there is none. The cost follows the number of files that have a signal, not the size of the tree.
- **Spotlight is incomplete, not slow.** It sets `kMDItemLastUsedDate` only for files opened through Launch Services (Finder, `open`, the Dock). A file only read by a program, or one opened from a terminal, has no date. 317 files carry it in this home folder.
- Worst case for a Location that holds hundreds of signals: each of the 98 slices pays about 60 ms, about as much as the slice's own enrich work (the pass takes about 70 ms per slice). That is not measured end to end: no 100k tree here has real signals.
- Windows Recent keeps the last few hundred files and the shortcut time follows the last open; GTK's list holds 500 files by default. Neither covers a whole Location. Not measured yet (workflow above).

## Decision

1. **Keep last-used as an enrichment, filled from the signals.** The port stays batched per folder; no per-file lookups. The enrich job already isolates failures: a port that fails or can't answer leaves the field empty and the enrich goes on.
2. **Coverage is the problem, so a fallback is always applied when reading.** The effective last-used time is `max(last_used_at, modified_at)`, **computed at query and detector time, never stored**. It follows the rule in ARCHITECTURE §12 (`max(mtime, atime, Kipple opens)`) with two changes:
   - Kipple's own opens (K-2.10) are written to `last_used_at` with source `kipple`, and the newest-wins rule in `apply_enrichment` keeps them against older OS signals. So they need no separate term.
   - `atime` is **not** used in the MVP. It is off or lazy on most systems (`relatime`, `noatime`, Windows' default) and the scan doesn't read it. `DirEntry` can carry it later at no extra system call (`lstat` returns it).
   Storing the fallback would make every rescan rewrite it; computing it costs one `max` in SQL (`max(coalesce(last_used_at, 0), modified_at)`) and the UI can show which one applied: `last_used_source` NULL means "modified time".
3. **A rescan keeps `last_used_at`** (an existing index test, and a new engine test); a signal is only replaced by a newer one.

## Left for later

- Spotlight query once per pass instead of once per slice, if a Location with many signals makes it matter (the app can hold the snapshot for the length of a pass).
- A last-used time is read only when an Item is enriched (new or changed). Files opened later keep the old value until something re-reads them: K-2.10 records opens made in Kipple; a periodic refresh of the signals is open.
- Windows and Linux numbers from the workflow, then fill in the tables above.
- Linux: `xbel` paths are compared as written; a symlinked folder in the list won't match the canonical path an Item has.
