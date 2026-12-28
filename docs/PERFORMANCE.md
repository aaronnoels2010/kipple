# Performance

How Kipple is held to its performance targets ([FUNCTIONAL_PLAN §0](FUNCTIONAL_PLAN.md#performance-targets-mvp)): what is measured, the numbers so far, and how the nightly benchmark catches regressions (K-8.4).

## What runs

| Piece | What it does |
|---|---|
| `kipple-cli bench --files N [--trash N]` | Generates a tree of N files and measures every target that runs without a window: first scan, `optimize`, rescans, enrich (with the OS's last-used signals), browse pages, search, thumbnails, building and validating a 10,000-operation plan, opening previews, hashing and the detectors. Prints `key=value` lines, the process's peak memory included. `--trash N` also moves N files to the **real Trash** and back with an Undo, so only use it on a machine whose Trash you don't mind (CI runners). Code: `crates/kipple-cli/src/bench*.rs`. |
| `cargo xtask bench-compare` | Compares a saved run with `bench/baseline.json` for one OS and tree size, writes a JSON summary and a Markdown table (the job summary), and fails on a regression. Code and unit tests: `xtask/src/bench_compare.rs`. |
| `.github/workflows/bench-nightly.yml` | Every night at 03:23 UTC: 100k files with 1,000 trashes, on `ubuntu-latest`, `windows-latest` and `macos-latest`. By hand (Run workflow): 100k or 1M files, the number of trashes, and optionally the idle-memory job. Artifacts: `bench-<os>-<files>` (`bench.txt`, `summary.json`) and `idle-memory-<os>`. |
| `scripts/bench/idle-memory.sh` / `.ps1` | The real app's idle memory (the idle-memory job): a release build started in portable mode (fresh `KippleData` next to the binary, so no user data is touched), first launch, window open, 45 s to start plus 30 s idle, the whole process family summed as in [spike S8](../spikes/s8-idle-memory/README.md). Median of 3 runs. |

A 100k run takes about 50 s on an M3 Max, plus the build; 1M takes about 6.5 minutes there. The macOS runner is much slower (spike S4: up to 14x on a 1M scan), so **1M runs on request only**.

## Targets and numbers

Laptop: Apple M3 Max (16 cores, 48 GB, macOS 27.2), release build, warm cache, 2026-12-20. Runners: GitHub-hosted `macos-latest`, `windows-latest` and `ubuntu-latest`, 100k files with 1,000 trashes, nightly run 50628011366 (2026-12-20); these are the numbers in `bench/baseline.json`. 1M on the runners: run by hand 50630410406 (2026-12-20), see [1M on the runners](#1m-on-the-runners).

| §0 target | Benchmark key(s) | Laptop 100k | Laptop 1M | macOS runner | Windows runner | Linux runner |
|---|---|---|---|---|---|---|
| Up to 1M files | the whole 1M run | – | ✅ completes, peak memory 145 MB (K-2.6 budget 150 MB) | ⚠️ completes, peak memory 210 MB | ✅ completes, 140 MB | ✅ completes, 123 MB |
| First scan of 100k files < 60 s | `first_scan_ms` | ✅ 2.9 s | 29.1 s (no target) | ✅ 2.9 s | ✅ 23.9 s | ✅ 2.1 s |
| Rescan of 100k unchanged files < 5 s | `rescan_ms` | ✅ 0.30 s | 5.2 s (no target) | ✅ 0.79 s | ✅ 3.4 s | ✅ 0.58 s |
| (rescan after 1% changed) | `changed_rescan_ms` | 0.62 s | 7.1 s | 0.88 s | 8.9 s | 0.74 s |
| List scroll, filtering < 100 ms | `browse_first_ms`, `browse_walk_worst_ms` (30 pages deep) | ✅ < 1 ms, < 1 ms | ✅ < 1 ms, < 1 ms | ✅ < 1 ms, < 1 ms | ✅ < 1 ms, < 1 ms | ✅ < 1 ms, < 1 ms |
| | `browse_worst_ms` (first page of 8 filters × 4 sorts × 2 directions) | ✅ 26 ms | ⚠️ 297 ms, see below | ✅ 57 ms | ✅ 33 ms | ✅ 33 ms |
| | `search_common_ms`, `search_rare_ms` (a page of a name search) | ✅ 16 ms, < 1 ms | ⚠️ 168 ms, < 1 ms, see below | ✅ 20 ms, 1 ms | ✅ 16 ms, < 1 ms | ✅ 18 ms, < 1 ms |
| | Browse memory in the webview | ✅ ≤ 3,000 rows (≈ 1 MB) kept, see below | ✅ same | same code | same code | same code |
| Selection < 100 ms | – | not measured (UI only; tests use a layout-less DOM) | | | | |
| Quick preview < 300 ms | `preview_worst_ms` (backend: checks, token, first response; text 200 KB, PNG 3 MB, PDF 8 MB, first 16 MB of a 64 MB video) | ✅ 2 ms | ✅ 2 ms | ✅ 22 ms | ✅ 5 ms | ✅ 15 ms |
| | `thumbnail_each_ms` (128 px of a 512 px PNG, OS generator then Kipple's decoder, cache miss) | 16 ms | 16 ms | 42 ms | 18 ms | 36 ms |
| Idle memory in the tray < 200 MB | idle-memory job: `idle_rss_mb`, `idle_private_mb` | ✅ 163 MB RSS with the window open (the tray is v1), see "Idle memory" | | ⚠️ 221 MB RSS, 71 MB private, window open, see "Idle memory" | ⚠️ 337 MB RSS, 109 MB private, window open | ⚠️ 591 MB RSS, 389 MB private, window open, software rendering |
| (Trash 1,000 files and Undo) | `trash_ms`, `trash_restore_ms` | 1.1 s, 6.8 s (5k tree), see "Trash" | | 0.96 s, 1.5 s | 140 s, 4.8 s, see "Trash" | 2.1 s, 0.47 s |
| (plans) | `plan_validate_ms`, `plan_build_ms` (10,000 Trash operations) | 0.24 s, 0.30 s | 0.31 s, 0.37 s | 0.31 s, 0.28 s | 0.53 s, 0.56 s | 0.13 s, 0.14 s |
| (background work) | `enrich_ms`, `hash_ms`, `detect_ms` | 9.0 s, 0.2 s, 1.2 s | 117 s, 4.9 s, 15.3 s | 3.7 s, 11.1 s, 1.9 s | 36.5 s, 7.0 s, 5.5 s | 1.7 s, 0.1 s, 2.4 s |
| (peak memory of the headless run) | `peak_memory_mb` | | 145 MB | 147 MB | 77 MB | 74 MB |

The runners are noisy (the same image varies up to 2x between days) and share their disk with the tree the run just wrote, so read the runner columns as orders of magnitude, not as a comparison between OSes.

### 1M on the runners

Run by hand 50630410406 (2026-12-20), 1M files with 1,000 trashes, one run per OS. The whole job, build included, took 11 minutes on macOS, 34 on Windows and 3 on Linux.

| Benchmark key(s) | Target | macOS runner | Windows runner | Linux runner |
|---|---|---|---|---|
| `first_scan_ms` | none at 1M | 69.4 s | 199.5 s | 14.3 s |
| `rescan_ms` | none at 1M | 41.9 s | 30.2 s | 3.3 s |
| `changed_rescan_ms` (1% changed) | none at 1M | 24.8 s | 65.3 s | 4.1 s |
| `browse_first_ms`, `browse_walk_worst_ms` | < 100 ms | ✅ < 1 ms, 1 ms | ✅ < 1 ms, 1 ms | ✅ < 1 ms, < 1 ms |
| `browse_worst_ms` | < 100 ms | ⚠️ 277 ms | ⚠️ 354 ms | ⚠️ 151 ms |
| `search_common_ms` | < 100 ms | ⚠️ 204 ms | ⚠️ 243 ms | ⚠️ 124 ms |
| `search_rare_ms` | < 100 ms | ✅ < 1 ms | ✅ 1 ms | ✅ < 1 ms |
| `preview_worst_ms` (backend) | < 300 ms | ✅ 10 ms | ✅ 6 ms | ✅ 6 ms |
| `peak_memory_mb` | 150 MB (K-2.6) | ⚠️ 210 MB | ✅ 140 MB | ✅ 123 MB |
| `enrich_ms`, `hash_ms`, `detect_ms` | none | 78.7 s, 50.5 s, 31.1 s | 334.3 s, 48.7 s, 66.0 s | 9.1 s, 0.7 s, 13.9 s |
| `plan_validate_ms`, `plan_build_ms` | none | 1.2 s, 0.22 s | 1.2 s, 1.0 s | 0.08 s, 0.10 s |
| `trash_ms`, `trash_restore_ms` | none | 1.3 s, 1.4 s | 339.6 s, 3.7 s | 0.96 s, 0.22 s |

- Browse with a rare filter and common-word search miss 100 ms on all three, as on the laptop (see "Over target at 1M").
- **macOS peak memory is over the budget**: 210 MB, against 145 MB for the same run on the laptop and 147 MB for 100k on the same runner image. The peak is reached before the detectors start (`peak_before_detect_mb` is also 210). The cause is not known.
- The baseline holds these numbers, so the comparer reports the misses as "over target (known)" and does not fail on them.

### Hashing on the runners: background I/O

`hash_ms` is 0.2 s on the laptop and 0.1 s on the Linux runner, but 11 s on the macOS runner and 7 s on the Windows runner, for the same 1,000 files (2 MB). Not a regression: the Hasher reads under `BackgroundIo` (`crates/kipple-engine/src/hash.rs`, `crates/kipple-platform/src/os/io_priority.rs`): `IOPOL_THROTTLE` on macOS and background mode on Windows put its reads behind every other disk access, and right after generating and scanning 100k files the runner's disk is still busy (writeback, Spotlight, Defender). Linux's idle I/O class has no effect on the runner's scheduler. That is the behaviour we want on a user's machine (hashing must not slow the user down); the baseline holds the runners' throttled numbers, so a change that makes hashing itself slower still shows. The detectors (`detector_*_ms`, about 60 to 120 ms on every runner) only failed the first nightly because the laptop baseline had them at a few milliseconds.

What the headless numbers leave out: rendering in the webview (decoding a picture, pdf.js, a video player's start, laying out rows). The preview numbers are the backend half of opening one; the rest needs the real app (K-8.7 E2E).

### Over target at 1M: browse with a rare filter, and common-word search

At 1M Items the first page of a **type filter sorted by name** takes 140 to 200 ms (images 190 ms, documents 147 ms, installers 137 ms, archives 141 ms; every other filter and sort stays under 30 ms). The generated names cluster by prefix, as real ones often do (every camera picture is `IMG_…`): sorted by name, the first images come after hundreds of thousands of other Items, so the 8,000-row window of the sort index (ARCHITECTURE §6.1) holds none, and the query falls back to the type index and sorts every match. K-2.9's own index benchmark (`browse_benchmark`, names mixed) never hits that case (≤ 14 ms). Not fixed in K-8.4, because the fix is a schema choice: composite `(type_category, name, id)` indexes (and per sort key) make these pages instant but cost disk (K-2.9's three sort indexes added 80 MB at 1M) and scan write time. At 100k the same pages take ≤ 26 ms.

Name search for a common word sorted by name has to sort every match (ARCHITECTURE §6.1): 90 to 170 ms at 1M, a known cost since K-2.2/K-2.9. Typing already waits 200 ms before it searches, so the result shows within about 0.4 s of the last key. Sorted by size, date or last used it stays under 35 ms. Not changed in K-8.4; a cache or a folded-name column are the options if it feels slow in use.

### Browse memory in the webview (fixed in K-8.4)

The Browse list used to keep every page it loaded (`useInfiniteQuery` without `maxPages`, K-2.9 note). One loaded row costs about 320 bytes of JavaScript heap (measured in V8 with realistic paths; JavaScriptCore is similar or larger), so scrolling through a 1M-Item list would have held about **320 MB**, over the 200 MB budget for the whole app. Now the list keeps at most 10 pages (3,000 rows, about 1 MB): scrolling on loads the next page and drops the first, scrolling back loads the dropped page again. The backend's keyset cursors only lead forward, so each page parameter remembers the one before it, and its row offset (`app/src/features/browse/useItems.ts`, test `useItems.test.tsx`). Rows before the loaded window are drawn empty until they load. Trade-offs: the details panel and keyboard selection lose an Item whose page was dropped (scroll back and it is found again), and "Rename listed" means the loaded rows.

### Trash

`kipple-cli bench --files 5000 --trash 1000` on the laptop: the Executor trashed 1,000 files in **1.1 s** (about 1.1 ms each, each Trash committed to the journal on its own, MVP_TASKS K-4.4) and the Undo put all 1,000 back in **6.8 s** (about 6.8 ms each). No §0 target covers it; the per-item commit is not the bottleneck at this size. The nightly runs the same 1,000 on each runner (`trash_*` keys): about 1 ms each on macOS and 2 ms on Linux, but **140 ms each on Windows** (140 s in all; the Undo takes 4.8 s). Likely cause: to record where each file went, the Windows backend lists the whole Recycle Bin before and after every move (`crate_trash::ids` and `find_new` in `crates/kipple-platform/src/os/trash_native.rs`), so each Trash costs more as the bin fills, quadratic over a batch. No §0 target covers it and a user rarely trashes 1,000 files at once, but it is the slowest number in the table; listing once per batch is the fix if it matters.

### Idle memory

§0 means idle **in the tray**, with the webview destroyed. The tray is v1 (FUNCTIONAL_PLAN), so the MVP app can't be measured that way; spike S8 measured that state with a stand-in app loading the real UI: 27 MB (Windows), 124 MB (macOS runner), 213 MB RSS / 145 MB PSS (Linux runner, software rendering).

What the idle-memory job measures instead is the real app **with its window open** on the first screen (onboarding), after a first launch: an upper bound for the tray state. Laptop, one run (`RUNS=1 WAIT=15 IDLE=20`): **163 MB RSS** over 4 processes, 126 MB physical footprint (without sudo, macOS hides the footprint of Apple's WebKit services, so that column only covers what it can see; CI has passwordless sudo). Runners (Run workflow with "idle memory" ticked, median of 3, 2026-12-20): macOS **221 MB RSS / 71 MB private** over 3 processes, Windows **337 MB RSS / 109 MB private** over 7 processes, Linux **591 MB RSS / 389 MB private** over 3 processes. RSS counts shared WebKit/WebView2 pages once per process, so it overstates; private memory is under 200 MB on macOS and Windows. Linux is over it: the runner has no GPU, so WebKitGTK renders in software (spike S8 saw the same with the stand-in app, 213 MB RSS). The window-open state is not the §0 state; the tray (v1) is where the target applies. An app with a 1M index open isn't measured here: the index lives in SQLite's page cache, bounded by `cache_size`, and the list by `maxPages` above.

## The nightly comparison

`cargo xtask bench-compare --run bench.txt --os <linux|windows|macos>` reads the entry `entries.<os>.<files>` of `bench/baseline.json` and, for every key in either:

- **times** (`*_ms`): fails when the run is over `time_factor` × the baseline (default 3) **and** over the baseline + 50 ms. The factor covers runner noise (the same runner image varies up to 2x between days); the 50 ms keeps keys of a few milliseconds from flapping.
- **peak memory** (`peak_*_mb`): fails over 1.5 × the baseline and over the baseline + 32 MB.
- **targets**: fails when a key was within its §0 target in the baseline and is over it now (first scan 60 s and rescan 5 s at 100k; browse and search 100 ms; preview 300 ms; peak memory 150 MB at 1M). A key already over its target in the baseline is reported as "over target (known)".
- counts (`items`, `hash_mb`, `trash_done`…) are shown, not compared. A key in the baseline but missing from the run is reported as "missing".

**No entry for the OS and size: nothing fails.** The table is still written, and the comparer prints the entry to paste. Every OS has an entry for 100k and for 1M today.

The 1M entries are from run 50630410406, started by hand (2026-12-20). The 100k entries are the runners' own numbers from nightly run 50628011366 (2026-12-20). The macOS one was first seeded from the laptop with `time_factor: 6`; the first nightly failed on it (`hash_ms` and two detectors, see "Hashing on the runners"), and it was replaced, without a `time_factor`.

### Updating the baseline

1. Run the workflow (or wait for the nightly). For an OS and size with no entry, the log of the "Compare" step prints `No baseline for <os> at <files> files … put this under entries.<os>."<files>"` and then the JSON. For one that has an entry already, download `bench.txt` from the run's artifact and print the JSON with an empty baseline: `echo '{"entries":{}}' > empty.json && cargo xtask bench-compare --run bench.txt --os <os> --baseline empty.json`.
2. Paste the JSON into `bench/baseline.json` under `entries.<os>."<files>"`, set `source` to the runner and date.
3. Update the table above, and commit both. A deliberate slowdown (a new feature that costs time) is handled the same way: commit the new baseline with the change and say why in the commit.

Run it locally: `cargo run -p kipple-cli --release -- bench --files 100000 > bench.txt && cargo xtask bench-compare --run bench.txt --os macos`.
