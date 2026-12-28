# Kipple: MVP Task Breakdown

The MVP (v0.1) broken into tasks, following the vertical slices in [ARCHITECTURE.md §13](ARCHITECTURE.md#13-mvp-build-order-vertical-slices).
Scope comes from [FUNCTIONAL_PLAN.md](FUNCTIONAL_PLAN.md), the design from [DESIGN.md](DESIGN.md), and terms from [CONTEXT.md](CONTEXT.md).
Repository: [github.com/aaronnoels2010/kipple](https://github.com/aaronnoels2010/kipple). CI, releases (GitHub Releases) and the update `latest.json` all live there.

**Sizes:** **S** ≤ 1 day · **M** 2–3 days · **L** about a week.
**Tracking:** tick the checkbox when a task meets its *Done when* criteria and the global Definition of Done below.

---

## Definition of Done (applies to every task)

- [ ] **Tests written first** (red → green → refactor) and passing in CI on **macOS, Windows and Linux**
- [ ] `cargo fmt`, `clippy` (including `disallowed-methods`), ESLint and type checks are clean
- [ ] **No user-visible text in code.** Strings live in `locales/en` + `locales/nl`, and the backend returns codes + parameters ([ADR-0004](adr/0004-i18n-codes-not-text.md))
- [ ] **No file mutation outside the Executor** ([ADR-0002](adr/0002-plan-review-apply.md))
- [ ] **No raw paths from the frontend** ([ADR-0007](adr/0007-backend-trust-boundary.md))
- [ ] UI uses design tokens only (no hex values), with keyboard access and a visible focus ring
- [ ] New source files carry `SPDX-License-Identifier: GPL-3.0-or-later`
- [ ] Docs updated where behaviour or terms changed (CONTEXT.md, ADRs, ARCHITECTURE.md)

---

## Overview

```mermaid
flowchart LR
  S0["0 · Setup & spikes"] --> S1["1 · Skeleton"]
  S1 --> S2["2 · Locations, scan, browse"]
  S2 --> S3["3 · Preview"]
  S2 --> S4["4 · Plan/Apply core"]
  S4 --> S5["5 · Detectors + cleanup UI"]
  S4 --> S6["6 · Rename"]
  S4 --> S7["7 · Move + tidy"]
  S3 --> S5
  S5 --> S8["8 · Hardening → v0.1.0"]
  S6 --> S8
  S7 --> S8
```

| Milestone | Outcome |
|---|---|
| **M0** | The risky assumptions (macOS permissions, Trash undo, scan speed, trash detection) are tested and the results recorded |
| **M1** | Kipple installs and starts on all three OSes from CI-built, unsigned installers |
| **M2** | You can add locations, scan, and browse/search your files |
| **M3** | Quick look and previews work safely, including on untrusted files |
| **M4** | Manual trash + undo works, with crash recovery proven by fault-injection tests |
| **M5** | Cleanup suggestions with reasons, review and trash: the core value of Kipple |
| **M6** | Batch rename with live preview and conflict handling |
| **M7** | Same-drive moves and one-click tidy presets |
| **M8** | **v0.1.0 released** |

Slices 3, 6 and 7 can run in parallel once their dependencies are done.

---

## Slice 0: Setup & spikes (→ M0)

Spikes are **throwaway** prototypes (`spikes/` folder, not shipped). Each one ends with a short write-up, and with an ADR when it changes a decision.

- [x] **K-0.1 Repository hygiene** · S
  - **Goal:** a repo that open-source contributors can work in.
  - **Done when:**
    - `README.md` (what, status, links to docs) exists.
    - `CONTRIBUTING.md` covers the **DCO sign-off**, TDD and the Definition of Done.
    - `CODE_OF_CONDUCT.md` and `SECURITY.md` exist.
    - `.gitignore` covers `target/`, `node_modules/`, `.omc/` and `spikes/**/out`.
    - There are issue and PR templates.
    - A script checks the SPDX headers.
  - **Still open:**
    - [ ] Code of Conduct contact (`[INSERT CONTACT METHOD]` in `CODE_OF_CONDUCT.md`)
    - [ ] Enable *Private vulnerability reporting* in the GitHub repo settings (linked from `SECURITY.md`)
- [x] **K-0.2 Toolchain pinning** · S
  - **Done when:**
    - `rust-toolchain.toml`, `.nvmrc`, pnpm and `.editorconfig` are in place.
    - `docs/DEVELOPING.md` lists the prerequisites per OS (Rust, Node, Tauri system dependencies, WebView2 and WebKitGTK notes).
- [x] **K-0.3 Spike S2: unsigned macOS + whether permissions survive updates** · M ([ADR-0008](adr/0008-macos-signing-without-notarisation.md))
  - **Goal:** find out whether an app signed without notarisation keeps its macOS folder permissions (TCC grants) across updates.
  - **Done when:** on a clean Mac, the flow download → first launch → grant folder access → update to a newer build has been tested with **an ad-hoc signature vs a self-signed certificate**. The result is recorded in **ADR-0008**, and the first-launch steps for the install guide are written up.
  - **Depends on:** a minimal Tauri hello-world.
- [x] **K-0.4 Spike S1: undo after moving to the macOS Trash** · S ([result](../spikes/s1-macos-trash/README.md))
  - **Done when:**
    - A prototype using `objc2` calls `trashItemAtURL:resultingItemURL:` and records the resulting URL.
    - Restoring the file works **without Full Disk Access**.
    - The behaviour on external and network volumes is documented.
- [x] **K-0.5 Spike S4: scan performance** · M ([result](../spikes/s4-scan-perf/README.md))
  - **Done when:**
    - There is a **synthetic tree generator** (100k and 1M files, realistic depth and names).
    - The `ignore` walker plus metadata collection (including file IDs) has been benchmarked on macOS, Windows (NTFS) and Linux (ext4).
    - Results are compared with the targets (first scan of 100k files < 60 s, rescan < 5 s), with a decision on the Windows enumeration path.
- [x] **K-0.6 Spike S9: Trash support per volume** · S ([result](../spikes/s9-trash-support/README.md))
  - **Done when:** there is a matrix of internal / USB exFAT / USB NTFS / SMB / NFS × macOS / Windows / Linux showing whether a Trash exists and how to detect it. The rule is that unknown counts as "no Trash".

---

## Slice 1: Skeleton (→ M1)

- [x] **K-1.1 Cargo workspace & crate boundaries** · S (`app/src-tauri` joins the workspace in K-1.2; its layering rule is already in place as `kipple-app`)
  - **Done when:**
    - The workspace contains `kipple-core`, `-index`, `-engine`, `-platform`, `-preview`, `-i18n-rs` and `-cli`, plus `app/src-tauri`.
    - `kipple-core` has **no I/O dependencies**, checked by a CI check that inspects the dependency tree.
    - `cargo-deny` is configured for licences (GPL-3.0 compatible) and advisories.
    - A clippy `disallowed-methods` list for file-mutating APIs is in place, with an allowlist for the executor and adapter modules.
- [x] **K-1.2 Tauri 2 app shell** · M
  - **Done when:**
    - React + TS + Vite run in Tauri.
    - Single-instance is enabled, and the minimum window size is 960 × 600.
    - **Capabilities are locked down:** no `plugin-fs`, no asset-protocol scope.
    - A strict CSP and a navigation guard are in place (only the app's own origin; external links open in the browser).
  - **Refs:** ADR-0001, ADR-0007.
- [x] **K-1.3 Typed IPC** · S
  - **Done when:**
    - tauri-specta generates `app/src/bindings`.
    - One command, `app.info`, works end-to-end.
    - CI fails if the generated bindings are stale.
    - A shared `Coded { code, params }` result type exists.
- [x] **K-1.4 Design tokens & theming** · M (the visible Light/Dark/System control is added with the shell/settings UI once i18n exists; the commands, event and hook are in place)
  - **Done when:**
    - `app/src/styles/tokens.css` matches `design.html`.
    - Tailwind v4 `@theme` mapping is set up.
    - **Fraunces, Instrument Sans and Martian Mono are bundled** (WOFF2, OFL).
    - Light / dark / system switching works, with the OS appearance coming from Rust and the user override saved in `config/settings.json`.
    - The `<Hen state>` SVG component exists.
  - **Refs:** DESIGN.md §3–5, §13.
- [x] **K-1.5 i18n plumbing** · M
  - **Done when:**
    - `locales/{en,nl}` and react-intl (ICU) are wired up.
    - The OS locale comes from `sys-locale`.
    - A pseudo-locale exists.
    - A **CI check fails** on missing or unused keys.
    - The `kipple-i18n-rs` build step generates the Rust mini-catalog (tray and notification keys in `locales/<lang>/tray.json`, ICU4X plurals).
    - The `trash.name` key is platform-aware.
  - **Refs:** ADR-0004.
- [x] **K-1.6 App shell UI** · M
  - **Done when:**
    - Sidebar, top bar and routing work, with empty screens for Overview, Browse, Cleanup, Rename, Tidy, History and Settings.
    - The keyboard map and cheat-sheet (`?`) work.
    - The empty states use the hen.
    - EN and NL both render without clipped text.
  - **Refs:** DESIGN.md §7, §10, §11.
- [x] **K-1.7 Logging & redaction** · S
  - **Done when:**
    - `tracing` writes rolling log files to the app log dir.
    - A redaction layer replaces paths with an **HMAC-SHA256 hash using a per-install salt**.
    - A panic hook and an error-string scrubber are in place.
    - Unit tests prove that no raw path reaches the log file.
- [x] **K-1.8 CI pipeline** · M
  - **Done when:** `ci.yml` runs clippy, Rust tests (including the bindings and Rust catalog checks) and the frontend tests and build (including the i18n checks) on **macOS, Windows and Ubuntu**, and the OS-independent checks once: fmt, the licence checks (`cargo-deny` + npm) and the SPDX check.
- [x] **K-1.9 Release pipeline** · M
  - **Done when:** a tag triggers `tauri-action`, which builds:
    - **Windows:** an NSIS installer (`currentUser`), an MSI, and a portable exe with a `portable` marker file.
    - **macOS:** a universal `.dmg`, signed using the result of K-0.3.
    - **Linux:** AppImage, `.deb` and `.rpm`.

    It also generates SHA-256 checksums and GitHub provenance attestations, and creates a draft release. The update key is generated, stored as a CI secret and backed up offline. Producing `latest.json` is ready for v1.
  - **Depends on:** K-0.3.
- [x] **K-1.10 Install guide** · S
  - **Done when:** `docs/INSTALL.md` (EN and NL) covers first launch on each OS (Open Anyway on macOS, More info → Run anyway on Windows, chmod for the AppImage) and how to verify the checksums.
- [x] **K-1.11 Spike S8: idle memory with the webview destroyed** · S
  - **Done when:** tray-only memory has been measured with the webview destroyed vs hidden on all three OSes, ADR-0004 is confirmed or adjusted, and the tray menu runs from the Rust catalog.

- [x] **K-1.12 Portable mode** · S
  - **Done when:** with a `portable` file next to the executable (the Windows portable zip ships one), Kipple keeps its config, data, cache and logs in a `KippleData` folder beside it instead of the per-user app folders, and never offers to update itself. Found while building K-1.9: the release already ships the marker, but the app doesn't read it yet.
---

## Slice 2: Locations, scan & browse (→ M2)

- [x] **K-2.1 Core domain types** · S
  - **Done when:** `Item`, `Location`, `TypeCategory`, facets, `VolumeCaps`, `Identity` and `ContentStamp` are defined in `kipple-core`, with extension → type classification and table-driven tests.
- [x] **K-2.2 index.db** · M
  - **Done when:**
    - The schema matches ARCH §6.1, including **FTS5 trigram** search on names.
    - The index is rebuilt when the schema version changes.
    - Batched upserts and keyset pagination work.
    - A query benchmark shows search < 100 ms at 1M rows.
  - **Result (M-series Mac, release):** 1M Items inserted in 62 s (≈ 16k/s, batches of 10k through a staging table); name search ≤ 80 ms for the first or next page of 100, 9 ms for rare words, < 1 ms for 1–2 letters. Common words ("invoice": ~10 % of names) are the slow case, because all matches are sorted by name.
  - **Notes from K-2.1:** store `FileId` (u128) as a 16-byte BLOB (it doesn't fit an SQLite INTEGER); give `ItemKind`, `LocationKind`, `TrashSupport` and `StorageKind` stable codes like `TypeCategory::code()`; add a column for `VolumeCaps.storage`.
- [x] **K-2.3 Platform ports framework** · L
  - **Done when:**
    - The traits from ARCH §8 exist with `Unsupported` handling.
    - There are **in-memory fakes**.
    - A **contract test harness** runs per OS in CI.
    - First adapters are done on all three OSes: `Volume` (ID, kind, capabilities), `ProtectedPaths` + `Bundles` (including `.git`), `Placeholder` and `SyncRoots`.
  - **Scope decision:** this task built the ports it has adapters for (`Volumes`, `Placeholders`, `SyncRoots`, plus `ProtectedPaths`/bundles). Each other §8 port (Trash, LastUsed, DownloadOrigin, InstalledApps, Screenshots, LockInfo, Permissions, Thumbnails) is added with the task that implements it, so its signature isn't guessed early.
  - **Notes from the K-2.3 review, for later tasks:**
    - K-4.6 (Trash): decide `TrashSupport::Yes` per volume (macOS `NSTrashDirectory`; Windows Recycle Bin switched off per drive / `NukeOnDelete`, max size; Linux `$topdir/.Trash-$uid`). Until then only Linux's home Trash says yes.
    - K-2.6 (walker): turn off cloud downloads for the whole process (macOS `setiopolicy_np(IOPOL_TYPE_VFS_MATERIALIZE_DATALESS_FILES, OFF)`, Windows `RtlSetProcessPlaceholderCompatibilityMode(PHCM_EXPOSE_PLACEHOLDERS)`), take placeholder attributes from the directory listing, check the Google Drive virtual drive (G:), cache `/proc/self/mountinfo` and the by-uuid lookup per scan, and confirm macOS bundles by `Contents/Info.plist` instead of the name only.
    - K-2.4/K-2.6: btrfs subvolumes share one filesystem UUID but can't rename across each other (`EXDEV`).
    - Windows sync roots: filter `UserSyncRoots` by the current user's SID instead of "folder exists". Linux network detection misses bare `fuse`, `virtiofs`, `vboxsf`, `afs` (treated as local).
- [x] **K-2.4 Location management** · M
  - **Done when:**
    - The default user folders can be toggled.
    - "Add folder" works **through a native dialog invoked from Rust** and returns a token.
    - The **online check by `volume_id`** works.
    - Offline locations keep their items and are never treated as deleted.
    - The sync-root flag is set.
    - Commands: `locations.*`.
  - **Notes:** Locations are stored in `locations.json` (ADR-0003 amendment); the index mirrors them. The "no Trash" badge waits for K-4.6 (until then macOS and Windows report "unknown" for every volume). Onboarding (which default folders start on) and the `location.online_changed` event come with K-2.6 / onboarding. From the K-2.4 review, still open: default folder rows don't show the offline / synced badges yet (iCloud Desktop & Documents and OneDrive Known Folder Move are the common sync cases); a folder picked in the dialog that *is* a default folder is stored as custom; a missing default folder (no Music) could be hidden instead of erroring.
- [x] **K-2.5 Job scheduler** · M
  - **Done when:**
    - The queue has priorities (interactive > scan > enrich > hash > thumbnails).
    - Jobs support cancellation tokens and pause/resume.
    - Progress events are throttled to 10 per second or fewer.
    - Concurrency limits depend on the kind of volume.
  - **Notes:** `kipple-engine::jobs`, described in ARCH §7.1. Each running job gets its own thread (jobs are blocking code), not a tokio task. Per-volume limits: SSD 4, unknown 2, HDD / removable / network 1.
  - **From the K-2.5 review, for later tasks:**
    - Platform: the `Volumes` adapters never report `Ssd` or `Hdd` yet, so most local volumes get the "unknown" limit. Detect it with Linux `/sys/block/*/queue/rotational`, macOS IOKit "Solid State", Windows `IOCTL_STORAGE_QUERY_PROPERTY` (`StorageDeviceSeekPenaltyProperty`).
    - K-2.6: keep the job ID → Location map behind the same lock the event sink takes (events for a job can arrive before `submit` returns), or add a tag to `JobSpec`. Keep the last scan's counts yourself: a finished job leaves the scheduler. De-duplicate `scan.start` per Location. Size the walker's threads from `volume_limit`. A job that queues follow-up jobs (enrich after scan) holds a `Weak` to the scheduler, never an `Arc`. Report progress per directory, not per file (it takes the scheduler's lock).
    - The app shell picks `max_jobs` and, on quit, cancels and waits (`wait_idle`) so a scan's open batch can commit. Don't forward every state event to the UI one-to-one: a burst of small enrich jobs makes three each.
    - Queued jobs are picked by a linear scan; switch to an ordered set if thousands of jobs get queued.
- [x] **K-2.6 Walker & diff** · L
  - **Done when:**
    - The parallel `ignore` walker runs with `standard_filters(false)`.
    - It respects exclusions, protected paths and opaque bundles/VCS dirs.
    - It diffs on `(size, mtime, ctime, file_id)` **per directory** (loading only `WHERE parent_path = ?`, never the whole location: S4 measured about 400 MB at 1M files otherwise), and clears hashes when an item changes.
    - **Windows:** enumerates with `FileIdBothDirectoryInfo` (falling back to std + per-file handle) and uses the path as identity on FAT/ExFAT.
    - Memory stays flat during a rescan: a test at 1M files keeps peak RSS below 150 MB.
    - Placeholders are only `stat`-ed.
    - `._*` AppleDouble companion files (created by macOS on FAT/ExFAT, spike S1) are marked as OS metadata: hidden from counts, and a folder holding only `._*` files counts as empty.
    - Commands: `scan.start | pause | resume | cancel | status`.
    - Tests use temp trees, and the K-0.5 targets are met.
  - **Notes from K-2.2:** normalise paths before they reach the index (`/r/` and `/r` are different rows today; a path without a file name is stored with the whole path as its name).
  - **From the K-2.4 review:** a Location may *contain* protected folders (a whole drive with `$Recycle.Bin`, a portable `KippleData` inside Downloads): the walker must skip every protected path it meets, not only check the Location's root.
  - **Decision:** not the `ignore` walker but Kipple's own per-folder parallel walker (`kipple-engine::scan`, ARCH §3 and §7.1). The per-folder diff needs whole folder listings, which `ignore` doesn't give, and Windows lists each folder with one `FileIdBothDirectoryInfo` call. It skips nothing for being hidden or gitignored, which was the point of `standard_filters(false)`.
  - **Result (M-series Mac, release, SSD walker):** 100k files: first scan 2.0 s, rescan 0.17 s. 1M files: first scan 20.5 s, rescan 3.4 s, peak memory 65 MB (scan connections use a 16 MiB SQLite page cache; with 64 MiB it was 124 MB). Run `cargo test -p kipple-cli --release --test bench -- --ignored --nocapture --test-threads 1`, or `cargo run -p kipple-cli --release -- bench --files 100000` (K-2.11).
  - **Left for later tasks:**
    - Exclusions: the engine takes them; their settings and UI come with Settings (FUNCTIONAL_PLAN §1). Until then the app scans with none. Name patterns match a single name (`node_modules`, `*.tmp`), not paths.
    - The app scans every enabled, online Location at startup and when one is added or switched on; removing or switching one off cancels its scan. Event: `ScanProgress`. **K-2.9** owns the browse-side events (`index.changed`, `location.online_changed`) and the locale strings for the scan codes (`scan_offline`, `scan_unreadable`, `scan_index_failed`, `scan_not_started`, `job_panicked`, `job_not_started`). Switching a Location off and quickly on again doesn't rescan it while the cancelled scan is still ending; pause/resume/cancel act on all scans at once. Onboarding (which default folders start on) is still open.
    - **K-2.7 / K-3.1:** on Windows, reading a cloud file downloads it whatever the process mode: check `is_placeholder` first (or open with `FILE_FLAG_OPEN_NO_RECALL`). A changed Item has `enriched_at` cleared: that's the "enrich again" signal. On macOS, xattr and permission changes bump ctime, so they count as changes too.
    - **K-5.4:** `empty_dir` treats a folder holding only OS metadata as empty.
    - The walker's thread count (`walker_threads`: SSD 8, unknown / network 4, HDD / removable 2) is separate from the scheduler's per-volume job limit. The benchmark uses the SSD setting; most volumes report "unknown" until SSD/HDD detection exists.
    - The walker doesn't cross into other volumes mounted inside a Location (Unix `st_dev`; Windows reports mounted folders as links). That also skips nested btrfs subvolumes and ZFS datasets.
    - Online-only folders aren't listed: files added to one in the cloud only show up once it's downloaded.
    - Faster when needed (the targets are met with room to spare): `ProtectedPaths::is_protected` costs about 3.7 µs per entry (≈ 3.7 CPU-s at 1M files); deciding the rules once per folder would make it ~0.1 µs. Also: decode index rows without copying, key the per-folder diff by name, and wake fewer walker threads per folder. Measure first whether rescans are bound by the walker or the writer.
    - Windows: `FileIdBothDirectoryInfo` gives 64-bit file IDs; ReFS uses 128-bit ones (`FileIdExtdDirectoryInfo`). The plain fallback has no file IDs or ChangeTime. Not yet checked: the Google Drive virtual drive (G:), and filtering sync roots by the user's SID.
    - Linux: cache `/proc/self/mountinfo` per scan; btrfs subvolumes share a UUID but can't rename across each other.
    - macOS bundles are still recognised by name only (`.key` and `.photoslibrary` have no `Contents/Info.plist` to confirm them by). Bundles are stored with size 0 (their contents aren't walked).
- [x] **K-2.7 Enrichers** · M
  - **Done when:**
    - Download origin is read on all three OSes.
    - The screenshot flag is set on all three OSes, including **localised names**.
    - Unknown extensions are sniffed with `infer`, and so are ambiguous ones (`.ts`: TypeScript or MPEG transport stream; `.key`: Keynote or a key file).
    - Setting the screenshot flag recomputes the type category (`TypeCategory::of`).
    - EXIF and dimensions are read.
    - Everything runs as low-priority batched jobs.
  - **Notes:** ports `DownloadOrigins` and `Screenshots` (plural, like `Volumes` and `Placeholders`). macOS reads the `com.apple.metadata:` xattrs directly, so Spotlight can be off; verified on real downloads and `screencapture` files. After a scan ends Done, the app queues enrich for that Location in slices (a few batches of 256 per job), so scans on a one-job volume never wait long; pause, resume and cancel of scans act on enrich too, and a scan or enrich run queued while paused is submitted paused. A rescan keeps the screenshot flag, and the origin while the file ID is the same; a re-enrich never erases a known origin. Image metadata comes from the first 1 MiB; a TIFF whose first IFD lies past it (libtiff's default) gets its size and orientation from one more small read, but not its EXIF. EXIF that a WebP, PNG or HEIF file keeps after more than 1 MiB of image data isn't read.
  - **Left for later tasks:**
    - **K-2.9:** the failure codes `enrich_offline`, `enrich_index_failed` and `enrich_cancelled` are only logged; they need locale keys once shown. `meta_json.taken_at` is in nanoseconds (above 2^53): decode it in Rust before IPC. Enrich progress has no total.
    - **K-3.x previews:** `apply_enrichment` replaces `meta_json` as a whole. When previews cache duration and page count there (§7.6), merge keys instead of overwriting.
    - Not yet checked on real systems: `FILE_FLAG_OPEN_NO_RECALL` on SMB shares (if a redirector rejects it, sniffing and EXIF are skipped on that share), Chromium's `HostUrl=about:internet`, a custom Spectacle file-name template, NFD file names on Linux. HEIF EXIF is read through `kamadak-exif`, but no real HEIC file is in the tests.
    - An enrich pass only follows a scan; there's no enrich at startup without one.
- [x] **K-2.8 Last-used signals (+ spike S3)** · M
  - **Done when:**
    - The `LastUsed` adapters work: batched Spotlight on macOS, Recent `.lnk` on Windows, `recently-used.xbel` and KDE on Linux.
    - `last_used_at` and `last_used_source` are filled.
    - Benchmark results on 100k files are recorded, with a fallback when a signal is too slow.
  - **Notes:** port `LastUsed` (`last_used_under(root)`: one call per folder, several signals per file allowed). The enrich job calls it once per pass (5 s budget, then the signals are dropped for the pass) and keeps the newest. S3 report: `spikes/s3-last-used/README.md`. Windows and Linux code compiles and is unit-tested on every OS, but only runs in CI.
  - **Left for later tasks:**
    - **K-2.9 / detectors:** show and sort by `max(last_used_at, modified_at)`, computed when reading; `last_used_source` NULL means the modified time applied. `atime` is not stored; `DirEntry` can carry it later at no extra call.
    - **K-2.10:** record "opened in Kipple" with `LastUsedSource::Kipple` in `last_used_at`; the newest-wins rule in `apply_enrichment` keeps it against older OS signals. There is no method for that write yet.
    - A last-used time is read only when an Item is enriched. A refresh of the signals for already enriched Items (for example when a Location is opened) is open.
    - Not verified on real systems: shortcuts made by Explorer (the contract test makes one with `WScript.Shell`), `.lnk` files whose LinkInfo has no local path (network or shell-folder targets are skipped), and paths in `recently-used.xbel` that go through symlinks.
- [x] **K-2.9 Browse UI** · M
  - **Done when:**
    - Virtualised list and grid views work, with sort, filters (type, size, date, status) and search (`items.search`).
    - The sidebar shows locations with online/offline dots.
    - Scan progress is shown.
    - A 1M-row index scrolls smoothly.
  - **Notes from K-2.2:** queries under 3 characters use LIKE, which only folds ASCII case and keeps accents (`ça` misses `Ça va.txt`); add a folded name column if that matters. Common words are the slow search case (all matches sorted by name, ~80 ms at 1M); measure cold-cache and on slower machines, and consider a hybrid plan.
  - **Notes:**
    - **Result (M-series Mac, release, 1M Items in 2 Locations, warm cache):** every first page and deep page (page 5001) of `items.query` takes at most 14 ms with any filter and sort (most under 1 ms; unfiltered pages about 80 µs). Name search takes at most 165 ms: 10 to 30 ms sorted by size, date or last used, and 90 ms for a common word sorted by name; a two-letter search sorted by name is the slowest (LIKE scan, 165 ms). Run `cargo test -p kipple-index --release --test browse_benchmark -- --ignored --nocapture` (`KIPPLE_BENCH_INDEX=<file>` keeps the 1M-row index between runs). Not measured cold-cache or on slower disks.
    - **Review fixes (1M Items, release, this Mac):** walking a whole rare list page by page was slow: hidden (1%) sorted by name took 1.2 s a page on average and 6.1 s at worst (the seek made the planner walk the name index and sort everything after the cursor). The fallback now seeks in a form no index holds, and Items sharing a sort value are found by the sort index alone: hidden 25 ms mean, 38 ms worst; hidden or online-only 10 ms mean, 15 ms worst; Location 2 (2%) 11 to 32 ms mean; images (10%) by name 91 ms mean, 290 ms worst before statistics. No composite or partial indexes were added: the numbers didn't justify them. `ANALYZE` took 6.9 s at 1M; with statistics images by name fell to 1.9 ms mean (75 ms worst) and by size to 2.8 ms (181 ms worst, cold pages). So the app runs `IndexDb::optimize()` (`PRAGMA optimize(0x10002)`, a 1000-row sample per index) after each scan. Cold-cache pages (rows nobody has read yet) are the slow ones; a walk page is budgeted at 400 ms in the benchmark.
    - Search is not cached: a page of a common word sorted by name takes 75 to 180 ms (the trigram match runs again with each page; sizes, dates and last used take 15 to 30 ms). Typing waits 200 ms before searching. A cache would need invalidation on every scan write; revisit if it feels slow in use.
    - No `maxPages` on the list: it needs backward cursors (a page before the first loaded one), which the keyset pages don't give. Memory stays unbounded for a full scroll (not measured); an `index.changed` refetch keeps only the first page. **K-8.4:** fixed with `maxPages` and backward fetching through remembered page params.
    - Schema version 4: new indexes `(size, id)`, `(modified_at, id)`, `(COALESCE(last_used_at, 0), id)` and partial ones for hidden and placeholder Items. Rows with no last-used time sort as 0 (the old end). The 1M-row index grew by about 80 MB.
    - The status filter means hidden, online-only (placeholder) and offline. Active, Stale and Cleanup candidate need K-2.8 and the detectors; "show hidden" as a global setting is v1.
    - No total count: a list knows only what it loaded, and the scroll bar grows as pages load (300 Items a page). Dragging the bar to the far end of a 1M list loads pages in order, so use sort and filters to get there. Memory for a fully scrolled 1M list is about 300 MB in the webview; add `maxPages` to the query if that matters.
    - Filters are single choices (one type, one size band, one date band, one status) from native selects. Custom size and date ranges, multiple types, folder navigation and the column view are for later; the backend already takes lists and free ranges.
    - A scan refetches the open list at most every 1.5 s through `index.changed`; the list keeps its loaded pages while it refetches them.
    - Enter and Space do nothing yet (Enter opens in K-2.10, Space is Quick Look in K-3.4). There is no preview pane, context menu or multi-select yet.
    - The failure codes `enrich_offline`, `enrich_index_failed` and `enrich_cancelled` are still only logged (enrich has no UI of its own). Scan codes have locale keys.
    - `items.get` returns the details (extension, MIME type, origin, last-used source, dimensions, `taken_at` in milliseconds, camera); nothing shows them until the preview pane (K-3.x).
    - Not verified by a click-through in the real app (tests use a mocked IPC and a layout-less DOM), so scroll smoothness is shown by the query timings and by the DOM holding only the rows on screen.
- [x] **K-2.10 Open & reveal** · S
  - **Done when:**
    - `items.open` asks for confirmation for executables, installers and scripts, and records an "opened in Kipple" last-used signal.
    - `items.reveal` works on all three OSes.
  - **Notes:**
    - `items_open(id, token)` and `items_reveal(id)` take an Item ID only. Rust re-checks that the Item's Location is enabled and online, that the path is still inside it and that it exists (`item_offline`, `item_outside_location`, `item_missing`), then calls `tauri-plugin-opener` (`open_path`, `reveal_item_in_dir`) from Rust; the webview has no opener permission.
    - **Confirmation is decided in Rust** (`kipple_core::open_risk`): installers (category), scripts (`.sh .ps1 .bat .cmd .py`…), programs (`.app` bundles, `.com .scr .jar .lnk .desktop`, sniffed PE/ELF/Mach-O) and, on Unix, files of no known type with the execute bit (FAT/exFAT mark every file executable, so the bit counts only for category Other). The first call returns `{ opened: false, confirm: { token, risk, name, placeholder } }`; only a second call with that single-use token (bound to the Item, valid 120 s) opens it. A fully compromised webview can still read the token and send it back; the check stops blind calls and mix-ups, not that. A stronger design (a native Rust dialog) would need localised text in Rust, against ADR-0004.
    - Opening a cloud placeholder is allowed (the user asked; the OS downloads it). A confirmation for one says so. The placeholder flag is the indexed one, not a fresh check.
    - A symlink is classified by its name and by its target's execute bit; its target is not checked to lie inside the Location.
    - A successful open writes `last_used_at` with source `kipple` through `IndexDb::record_last_used` (newest wins, the same rule as enrichment). Failing to record is only logged. A rescan does not undo it.
    - UI: Enter or double-click opens, `R` reveals (both in the cheat sheet), and a small Open / Show in folder bar appears under the list when an Item is selected. Enter no longer shows as Rename in the cheat sheet (F2 only). There is no context menu yet.
    - Not verified: Reveal on Windows and Linux (the opener plugin supports them; nothing here ran there), real clicks and a real launch in the app, the Windows execute rules (`.lnk`, `.com`).
- [x] **K-2.11 CLI harness** · S
  - **Done when:** `kipple-cli scan <dir>`, `kipple-cli bench` and `kipple-cli gen-tree` work and are used by the integration tests.

---

## Slice 3: Preview (→ M3)

- [x] **K-3.1 `kipple-preview://` scheme** · M
  - **Done when:**
    - Short-lived tokens are issued per item (`preview.open`).
    - The handler refuses placeholders, protected and excluded paths, and offline locations.
    - Responses carry an explicit MIME type and `nosniff`, and **support Range requests**.
    - Security tests cover path traversal and placeholder hydration.
  - **Refs:** ADR-0007.
  - **Notes from K-3.1:**
    - `preview.open(item_id)` (`preview_open`) returns `{ url, kind, mime, size }` or a refusal code (`preview_not_found`, `preview_not_a_file`, `preview_placeholder`, `preview_protected`, `preview_excluded`, `preview_offline`, `preview_unsupported`, `preview_unreadable`). The URL is `kipple-preview://localhost/<token>` (`http://kipple-preview.localhost/<token>` on Windows); the CSP allows both in `img-src`, `media-src` and `connect-src`. A token is 128 random bits, lives 5 minutes after its last use, and at most 64 are alive. It stands for the Item ID: the path is looked up in the index and every check runs again on each request (a file that became a placeholder after `preview.open` is refused).
    - Checks come before the open: item kind, offline Location, excluded, protected path, the index's placeholder flag and the live `Placeholders` port (an unanswerable port fails closed), `symlink_metadata` (links are never followed). On Windows the open also uses `FILE_FLAG_OPEN_NO_RECALL`. Responses are cut to 16 MiB; a request without Range for a file over 128 MiB gets the first 16 MiB as a 206.
    - The kind and MIME type come from the file name only (`kipple-preview::kind`); an unknown name is sniffed as text (first 8 KiB). HTML and XML are `text/plain`.
    - Exclusions: there is no exclusions setting yet, so `Target::excluded` is always false (`app/src-tauri/src/preview.rs`, next to the same gap in `scans.rs`).
- [x] **K-3.2 Thumbnails** · M
  - **Done when:**
    - The provider chain works: OS-native (QuickLookThumbnailing, `IShellItemImageFactory`, freedesktop) → `image` crate → icon.
    - An LRU disk cache with a size cap is keyed by `(path hash, size, mtime)`.
    - HEIC works where the OS supports it.
  - **Notes from K-3.2:**
    - New port `Thumbnails` (`kipple-platform`): returns PNG bytes. macOS: QuickLookThumbnailing through `objc2-quick-look-thumbnailing` (a generic icon counts as "none"; verified to give a 64x64 PNG here). Windows: `IShellItemImageFactory` with `SIIGBF_THUMBNAILONLY`, declared by hand over windows-sys and re-encoded to PNG; compiled and clippy-checked for `x86_64-pc-windows-msvc` from macOS, **not run on Windows**. Linux: `*.thumbnailer` files under the XDG data dirs and `mime/globs2`, run without a shell, 20 s limit, PNG-checked output; tested with a fake thumbnailer, **not run against a real desktop**.
    - Chain in `kipple-preview::thumbs`: OS port, then the `image` crate (png, jpeg, gif, webp, bmp, tiff; files over 64 MiB are skipped; never enlarges), then "none" (the UI draws an icon). "None" is cached too. Sizes round up to 64, 128, 256 or 512.
    - Cache: a folder `thumbnails/` in the app cache dir, files named `<sha256(path)[..16]>-<size>-<mtime_ns>.png`, cap 256 MiB, least recently used evicted first (a hit touches the file; the order survives a restart).
    - `preview.thumbnail(item_id, size)` (`preview_thumbnail`) runs as a `Priority::Thumbnails` job on the scan scheduler (so scans and enrich runs go first) and returns the same `{ url, ... }` shape for a token that serves the PNG, or `null` for "draw an icon". Placeholders are refused before the generator runs. Thumbnail jobs don't take a per-volume slot yet (the catalog doesn't expose the volume).
    - HEIC: macOS via QuickLook, Windows via the shell when the HEIF extensions are installed, Linux via a thumbnailer. Not checked on Windows or Linux.
- [x] **K-3.3 Preview renderers** · M
  - **Done when:**
    - Image, PDF (pdf.js **pinned ≥ 4.2.67**, eval disabled), video/audio, text/code (CodeMirror read-only, first N KB), CSV table and Markdown (no raw HTML) render.
    - SVG is shown only via `<img>`, and HTML files as text.
    - There is an "open in default app" fallback.
  - **Notes from K-3.3:**
    - `app/src/preview/`: `PreviewPane({ itemId, onMeta?, onOpenDefault? })` calls `preview_open` and picks the renderer by `kind`. K-3.4 only needs to mount it, pass `items.open` as `onOpenDefault`, and persist what `onMeta` reports (`{ pages }`, `{ durationSeconds }`) into `meta_json` (merge keys, see K-2.7).
    - Renderers: `<img>` (SVG too), `<video>`/`<audio>`, pdf.js, CodeMirror 6 read-only for text and code (first 64 KB, plain, no language packs yet), CSV table (first 200 rows of the first 256 KB), react-markdown (raw HTML dropped, links and images shown as text). HTML and XML are text.
    - pdf.js is `pdfjs-dist` 6.5.438, pinned exactly (a test checks the pin and ≥ 4.2.67). This version has no eval code path; `isEvalSupported: false` is passed anyway. The legacy build is used for old WebKit. The PDF is fetched whole (up to 64 MiB) and opened from bytes, with `useWasm: false`: the CSP has no `'wasm-unsafe-eval'`, so JPEG 2000 images in PDFs may not draw. Fonts a PDF doesn't embed come from the OS.
    - CodeMirror adds a `<style>` element: it gets Tauri's nonce through `EditorView.cspNonce` (same nonce as `styleNonce.ts`). **Not checked in a release build** (`pnpm -C app tauri build --debug`), nor the PDF worker under the release CSP. Do that with K-3.4, when the pane is mounted.
    - Text is selectable but not editable. Syntax highlighting is not in; `@codemirror/lang-*` can be added by extension later.
- [x] **K-3.4 Quick look & metadata panel** · M
  - **Done when:**
    - `Space` toggles the preview, with arrow keys moving between items.
    - The metadata panel shows size, dates, location, origin, last used (with its source), EXIF, duration and page count, cached back into `meta_json`.
    - There are placeholder and offline states.
- [x] **K-3.5 Spike S5: WebKitGTK codecs** · S
  - **Done when:** H.264, HEVC and VP9 playback is tested on Ubuntu and Fedora, and the fallback UX is confirmed.
  - **Notes from K-3.5:** the probe and workflow are in (`spikes/s5-webkitgtk-codecs/`, `.github/workflows/spike-webkitgtk-codecs.yml`: manual run, or a push of that file on `mvp`). It runs a real WebKitGTK view under Xvfb in clean `ubuntu:24.04` and `fedora:latest` containers, with the stock GStreamer plugins and then with the usual extra codec packages. **Run on 20 Dec 2026** (CI run 50628011358): the results table and decision are in the README. Stock Ubuntu and Fedora play VP9 only; with the extra packages Ubuntu adds H.264 (HEVC stalls) and Fedora adds HEVC (H.264 stays refused, VP9 stalls). No code change: `canPlayType` is not trusted and the fallback covers refused and stalled files; `docs/INSTALL.md` (+ nl) tells Linux users which packages to add. The fallback UX (message plus "Open in default app") is built in K-3.3 (`MediaPreview`) and covered by a test.

---

## Slice 4: Plan/Apply core (→ M4)

The safety foundation. **This slice gets the most thorough tests.**

- [x] **K-4.1 Plan, Operation & Issue types** · S
  - **Done when:** the core types from CONTEXT.md exist (Move, Rename, Trash, CreateDir, RemoveEmptyDir; all Issue kinds) with serde and specta, and plans are pure data.
- [x] **K-4.2 Validator** · L
  - **Done when:** pure functions plus platform facts check:
    - locations and destination tokens, and protected paths,
    - collisions on the file system and within the plan,
    - **name validity per OS** (reserved names, trailing dots and spaces, length, illegal characters, NFC/NFD),
    - **case-only renames** (two steps),
    - **`NoTrashOnVolume`** (blocking), `CrossVolumeNotSupported`, placeholders and the sync-root notice.

    Covered by property tests.
  - **Notes (for K-4.4+):**
    - Code: `kipple_engine::validator` (`validate`, `revalidate`, the `Facts` trait, `FakeFacts`) and `kipple_core::names`. Design rules are in ARCHITECTURE §7.2 ("How the Validator is built").
    - **K-4.4 must write the real `Facts`** (the app/engine implementation): `volume_of` (walk up to the nearest existing ancestor, for destinations a plan creates), `entry` (lstat + file ID; case-insensitive lookup on case-insensitive volumes), `is_placeholder` / `sync_provider_of` from the ports (K-2.6 notes: attributes only, never a download), `resolve_parent` (canonical parent via `canonicalize`/`GetFinalPathNameByHandle`, walking up to the nearest existing ancestor; keep the final name as written; `None` if it fails: the Validator then raises `OutsideLocations { why: unresolvable }`; on Windows it also refuses any 8.3 short-name component left in the result), `is_protected` from `ProtectedPaths`, `lock_holder` (Windows Restart Manager; `None` elsewhere), the destination-token folders. No such implementation exists yet.
    - Not checked, left to the Executor (it fails the entry with a code and the batch goes on): a destination folder that doesn't exist and no earlier operation creates; moving a folder into itself; `RemoveEmptyDir` of a folder that isn't empty. Duplicate re-hash and the Windows lock check are apply-time work (K-4.5).
    - `CreateDir` of something that exists is a `Conflict`, so planners must not emit it for existing folders; that keeps Undo's `RemoveEmptyDir` from removing a folder the user had already.
    - Resolutions are not applied by the Validator. K-4.4/K-4.9 turn a resolution into plan changes (`Replace` becomes `Trash(existing)` before the move, `KeepBoth` a new name) and re-validate.
    - Property tests use `proptest` (dev-dependency of `kipple-core` and `kipple-engine`).
- [x] **K-4.3 state.db** · M
  - **Done when:** the schema matches ARCH §6.2, **`synchronous=FULL`** is set, migrations are forward-only, and an **automatic backup before migrating** is in place and tested.
- [x] **K-4.4 Plan store & commands** · M
  - **Done when:**
    - `plans.get | discard | apply(plan_id, resolutions, consent?)` work.
    - **Plans are re-validated at apply time.**
    - Plans expire.
    - The frontend can only refer to item IDs and tokens.
  - **Notes from CI on Windows:** the real `Facts::resolve_parent` must put the final name back with `kipple_core::paths::child`, never `Path::join`: on Windows `join("a:b")` is drive `a:`, so the name would leave its folder.
  - **Notes (for K-4.7, K-4.10, K-5.7, K-6.2, K-7.1):**
    - Code: `kipple_engine::plans` (`PlanStore::{build, get, discard, apply}`, `Resolutions`, `Consent`, `trash_operations`, `source_of`), `kipple_engine::platform_facts::{PlatformFacts, Ports}` (the real `Facts`), `StateDb::{put_plan, plan, claim_plan, release_plan, set_open_plan_status, expire_plans, prune_plans}` in `kipple_index`, and `app/src-tauri/src/plans.rs` (commands `plans_trash | plans_get | plans_discard | plans_apply`, event `BatchProgress`, `PlansState::build`). Tests: `crates/kipple-engine/tests/plans.rs` (on the Executor rig) and the unit tests in `plans.rs`.
    - **Planners (K-5.7 cleanup, K-6.2 rename, K-7.1 move, tidy):** make `Operation`s from Items (`source_of(&item)`; Item IDs go through `item_access::checked_items` (batched), and `check_in_location` is shared with open/reveal), then call `PlansState::build(kind, operations, &locations, skipped)` (app) or `PlanStore::build` (engine). The view, apply, resolutions, consent, progress and expiry come with it. `plans.rename` and `plans.move` are not added as commands: they need the rename engine (K-6.1) and destination tokens (K-7.1), and add one command each on top of `build`. Destination-token folders go in `PlatformFacts::with_destination_roots`.
    - **TTL:** 30 minutes (`PLAN_TTL`), decided here; documented in ARCHITECTURE §7.2.
    - **The UI (K-4.10)** gets a `PlanView` (names, sizes, issue codes and params; never a path) and an opaque `id`. `plans_apply(plan_id, resolutions, consent?)` returns a `BatchReportView`. `plan_needs_confirmation` carries `ops` and `bytes` in its params: apply again with `consent.confirmed`. `consent.delete_permanently` is the typed N. Error codes are `plan.error.<camelCase>` in `locales/` (`features/plans/planErrors.ts` maps them); the per-entry codes are `apply.error.<code>` (not added yet: K-4.10).
    - **Recovery (K-4.7)** resumes from the stored plan: `plan.ops_json` holds the operations that ran (resolutions applied), and `batch.plan_id` points to it. Plans are pruned a week after closing, so Resume must read the plan before then (or K-4.7 copies what it needs into the batch).
    - **Retry/Replace (K-4.9):** `apply_resolutions` (`plans/resolve.rs`) is where Replace goes: a `Trash(existing)` before the move. It needs the existing file's `Source` (`FileOps::stat` plus the volume). Undo (K-4.8) builds its plan with `PlanKind::Undo` and the same `build`.
    - **Not done:** Windows Controlled Folder Access is always passed as off (no Permissions port yet); the lock check reports nothing (see ARCHITECTURE §7.2); after an apply the touched Locations are rescanned (no watcher yet).
- [x] **K-4.5 Executor** · L
  - **Done when:**
    - Batches are **write-ahead**: all entries are pending before the first operation.
    - Operations and sub-steps run with per-entry status, and status updates are group-committed.
    - Error codes are classified (ARCH §7.2).
    - The apply policy (limits, `allow_permanent_delete`) is enforced.
    - Progress events are emitted.
  - **Notes from K-2.1:** re-validate with `same_file && !may_differ` (inode reuse); a rename changes ctime, so compare undo against the stamp taken *after* each operation.
  - **Notes (for K-4.4, K-4.7, K-4.8, K-4.9, K-4.10):**
    - Code: `kipple_engine::executor` (`Executor::new(state, facts, volumes, files, trash).apply(&plan, &ApplyRequest)`), the journal store in `kipple_index` (`StateDb::begin_batch | update_entries | finish_batch | batch | batches_with_status | entries`) and the vocabulary in `kipple_core::journal` (`BatchStatus`, `EntryStatus`, `ErrorCode`, `ApplyPolicy`). The tests are `crates/kipple-engine/tests/executor.rs` and `executor_faults.rs`, on the rig in `tests/common/mod.rs`.
    - **Journal shape.** One entry per step: `(batch, seq, step)`, `seq` = the operation's index in the plan, `step` = `""` or, for a case-only rename, `to_temp` and `to_final` (with `tmp_path` = `<dir>/.kipple-case-<plan>-<seq>`). Entry status: `pending` (written ahead), `done`, `failed`, `skipped`, `unknown`. `identity_json` = the plan's `Source.identity`, `content_json` = its `ContentStamp`, `src_path` / `dst_path` / `tmp_path` as the step saw them, `undo_json` = `UndoInfo` (`moved`, `trashed`, `created`, `removed_dir`, `permanently_deleted`), `error_code` + `error_params_json` (small: `role`, `app`, `reason`; never a path).
    - **What is committed when.** The write-ahead transaction (batch `running` + every entry `pending`) is committed before the first operation. Status updates are group-committed (`GroupCommit`: 64 entries or 250 ms). A **Trash** (and a permanent delete) is committed **at once**, with its location in `undo_json`, because that record is the only way back. So after a crash, a non-Trash `pending` entry may in fact be done (find the file by identity at `src`, `dst` or `tmp`), and a Trash `pending` entry may be in the Trash with no recorded location (report `unknown`, point to Finder's Put Back).
    - **Fault injection** (`Faults` trait, `FaultPoint { seq, step, phase }`, `Fault::{None, Crash, Fail(kind)}`): `Crash` returns `ExecutorError::Crashed` on the spot and drops the unflushed group, like a killed process. **K-4.7 reuses it:** `executor_faults.rs` has the scenario, the enumeration of every point (`all_points`), and the invariants (`assert_nothing_lost`, `locate` by file ID) to build the recovery suite on.
    - **K-4.4 (plan store, apply command) must:** write the real `Facts` (see K-4.2 notes); call `Executor::apply` with an `ApplyRequest` (`ApplyPolicy::manual()` / `rule()`, `confirmed` after the user said yes to `NeedsConfirmation`, `permanent_delete_consent` = the N the user typed in "delete N"); apply conflict resolutions to the plan *before* (a `Conflict` still in the plan is skipped as `conflict`); mark the plan `applied`; forward `ApplyEvent::Progress` as `batch.progress` (already throttled to 10/s; the last event is `Finished(report)`); map `ExecutorError::{Expired, NeedsConfirmation, PolicyExceeded}` to codes. The `Volumes` the Executor gets must give `caps.stable_file_ids` right, because identity checks depend on it. `Windows`: pass `with_controlled_folder_access(true)` when the Permissions port says it is on.
    - **K-4.7 (recovery):** done, see its Notes.
    - **K-4.8 (undo) needs:** `undo_json` has what the inverse plan needs: `moved` has the identity and content stamp *after* (compare against them, not the planned ones); `trashed` has the `TrashLocation` for `Trash::restore` (which never replaces: `Exists` = something took the place, offer another name); `created` / `removed_dir` become `RemoveEmptyDir` / `CreateDir`; `permanently_deleted` has no undo. A case-only rename's undo is the `to_final` entry's. Undo runs through `Executor::apply` with `PlanKind::Undo`.
    - **K-4.9 (replace, retry):** skipped and failed entries carry `error_code`; `BatchReport.errors` already groups them for the "12 files skipped" report. Retry builds a plan from the entries whose code is retryable (`locked_by_process`, `conflict` after the user resolved it…).
    - **K-4.10 (UI):** the codes are in `kipple_core::journal::ErrorCode::code()` (`apply.error.<code>` in `locales/`); the consent dialog sends the typed number.
    - **Not done here (needs a plan field):** the duplicate **re-hash at apply time** (ARCH §7.2): the plan has to carry the "kept copy" of a duplicate group and its full hash; add it to K-5.x's cleanup plan and check it in the Executor before `Trash`. The Windows **lock check** is done through `Facts::lock_holder` at re-validation time, and `ERROR_SHARING_VIOLATION` maps to `locked_by_process`.
    - **Behaviour to know:** an operation's source is re-checked at apply time (`same_file`, and for files `!may_differ`; a folder's stamps are not compared, because earlier operations of the same plan change them). A second operation on the *same file* in one plan therefore fails `content_changed`: planners must not emit one (a rename changes ctime). A folder moved into itself is `conflict` with `reason: into_itself`.
    - **Perf note:** a Trash entry is committed at once (`synchronous=FULL`). Measured: 1,000 trashes through the fake Trash take 0.86 s in release (`cargo test --release -p kipple-engine --test executor -- --ignored --nocapture a_thousand`), so no grouping with reconciliation is needed; the OS Trash call is the larger part on a real disk. Windows: the new item is found by listing the Recycle Bin before and after (the `trash` crate returns nothing). Linux: only the `info/` file names are listed before and only the new `.trashinfo` files are read after. `volume_of` is asked once per folder per apply, and `supports` once per volume for 2 s.
    - **Review fixes (K-4.5 / K-4.6):** every rename, create and remove flushes the folders it changed (`FileOps::sync_dir`; `fsync` on Unix, nothing on Windows where NTFS journals metadata and a folder handle can't be flushed) before the entry is recorded; the destination's folder is re-checked as a real folder (not a link) right before a move (`conflict` + `reason: destination_not_folder`); permanent delete refuses a folder that isn't empty (a recursive delete would also take what was added after the review; MVP plans delete files one by one); an unmapped blocking Issue skips as `conflict` instead of running; `ErrorCode::Placeholder` was removed (a placeholder is only a warning); the fakes are behind the `fakes` feature of `kipple-platform`.
    - **Windows Recycle Bin, what is checked and what is left:** `supports` is false for a drive whose `NukeOnDelete` is set (per drive under `HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\BitBucket\Volume\{GUID}`, else the global key), and an item bigger than `MaxCapacity` is refused as `no_trash_on_volume`. Left: when `MaxCapacity` isn't set the default (a percentage of the drive) isn't known, so no size check; group-policy overrides (`HKLM`) aren't read; the registry reads and the restore have never run on Windows (compile-checked only).
- [x] **K-4.6 Trash port with restore** · M
  - **Done when:**
    - `supports(volume)` works on all three OSes, using the rules proven in K-0.6 (ARCHITECTURE §8). A contract test asserts that **trash is never called on a Windows network drive or UNC path**, where S9 showed the call silently deletes permanently.
    - Trash and restore work on Windows and Linux via the `trash` crate, and on macOS via NSFileManager (from the K-0.4 spike).
    - Restores use the no-overwrite primitives from ADR-0002 §9, including the ExFAT fallback, and are tested on APFS, Mac OS Extended, ExFAT and FAT32 images in CI.
    - An entry is marked done only after its trash location has been recorded.
    - `TrashUsage` works.
  - **Notes (for K-4.4+):**
    - Code: `kipple_platform::{Trash, GuardedTrash, TrashBackend, NativeTrash, FakeTrash, TrashLocation, TrashError, TrashUsage}` and `kipple_platform::{FileOps, NativeFileOps}` (stat, **no-overwrite rename**, create dir, remove empty dir, permanent removal: the only file-changing calls the Executor makes). macOS: `os/macos_trash.rs` (NSFileManager via `objc2-foundation`); Windows and Linux: `os/trash_native.rs` (the `trash` crate, `=5.2.9` as in spike S9).
    - **Safety.** `GuardedTrash::trash` checks `supports(volume)` (and, on Windows, `is_windows_network_path`) *before* any OS call; unknown = no Trash. The contract test `trash_is_never_called_on_a_windows_network_path` / `..._network_volume` runs on every OS against a recording backend (`FakeBackend::trashed()`).
    - **`supports(volume)` is a port call, not a `VolumeCaps` field.** `NativeVolumes` still reports `TrashSupport::Unknown` for volumes that need the probe (macOS local, Windows fixed, Linux off the home device). **K-4.4's `Facts::volume_of` must set `caps.trash` from `Trash::supports`** (`Yes` or `No`) so the Validator's `NoTrashOnVolume` sees the real answer. The macOS probe creates `<volume>/.Trashes/<uid>` like Finder does (S9).
    - **Restore.** macOS: `renamex_np(RENAME_EXCL)`, `NSFileManager` fallback on ExFAT (tested on real images). Linux: our own no-overwrite rename from `<trash>/files/<name>` (the `.trashinfo` is the recorded location), then the `.trashinfo` is removed. Windows: the item's `$R` file is moved with `MoveFileExW` without replace and its `$I` record removed (`os/recycle_bin.rs`), not with the `trash` crate's `restore_all`, whose check-then-Shell-move can replace a file that appeared in between; any target path works. A `.trashinfo` / `$I` record that can't be removed does not turn a finished restore into an error. `TrashError::Exists` = something is at the target; `GoneFromTrash` = emptied.
    - `Ok(None)` from `trash` = it was trashed but its place can't be told (the Executor records `unknown`).
    - **TrashUsage:** macOS `~/.Trash` size or `Unavailable` without Full Disk Access; Windows `SHQueryRecycleBinW`; Linux the sum of the `files/` folders of every trash. External-volume Trashes on macOS are not summed yet.
    - **CI:** the `trash-images` job (macOS) runs `cargo test -p kipple-platform --test trash_images -- --ignored` on APFS, Mac OS Extended, ExFAT and FAT32 images (and a read-only one). Passed locally on all four. The Windows and Linux adapters are compile-checked only (`cargo clippy -p kipple-platform --target x86_64-pc-windows-msvc` and `x86_64-unknown-linux-gnu`); `tests/trash.rs` is their runtime contract in the CI matrix and has not run there yet.
- [x] **K-4.7 Recovery** · L
  - **Done when:**
    - On startup, Kipple **reconciles interrupted batches by identity** (dst / src / trash / unknown).
    - `recovery.resume | rollback` work.
    - A **fault-injection suite** covers a crash at every operation and sub-step, plus simulated power loss (uncommitted state dropped).
    - No scenario loses a file or guesses an outcome.
  - **Notes (for K-4.4 and K-4.10):**
    - Code: `kipple_engine::recovery::reconcile_interrupted(state, volumes, directories, now)` (startup; changes `state.db` only, never a file), `Executor::resume(batch, plan, request)` and `Executor::rollback(batch, request)`. Tests: `crates/kipple-engine/tests/recovery.rs` on the fault suite's scenario (`tests/common/mod.rs`: `scenario`, `all_points`, `assert_nothing_lost`, `locate`).
    - **Startup (K-4.4 wires it):** call `reconcile_interrupted` once before the first apply. It marks every `running` batch `interrupted` and settles each `pending` entry by file identity, from a listing of the folders the entry knows: at the destination = `done` (with the undo info it would have had), at the source = stays `pending` (not started), at the temporary name = a case-only rename between its two steps, nowhere = `unknown` (`outcome_unknown`). A Trash whose item left its place is `unknown` (`trash_location_unknown`): it is in the Trash, but where is not recorded (Finder's Put Back / the Recycle Bin), and the Trash port has no listing to look for it. It returns a `Reconciled` per batch (counts) for the "interrupted" banner; it is idempotent.
    - **Resume** runs what was not started in the same batch (the batch goes back to `running`, then `completed` or `partial`). The caller passes the plan the batch was made from (`batch.plan_id` is its ID; `NotResumable` if the batch isn't `interrupted` or the plan doesn't fit it). The remaining operations are validated again against the files as they are now. An expired plan is `Expired` (resume refuses; roll back instead). `unknown` entries are never run again.
    - **Rollback** builds the inverse of the `done` steps from the journal (see K-4.8) and applies it as a batch of kind `undo` (`source_ref` = the batch ID), then marks the batch `rolled_back` and closes the steps that never ran as `skipped` with `interrupted`. A file that was changed or moved since is skipped and listed in `UndoReport.skipped`, never forced. A rollback or undo that crashed before leaves nothing under a hidden name: the next one finishes a stranded case-only rename first.
    - **K-4.10 (UI):** needs the interrupted-batch banner (`Reconciled`), the Resume / Roll back choice, and texts for `interrupted` and `outcome_unknown` (`apply.error.<code>`) and for `UndoSkipReason::code()`.
    - **Seam:** an interrupted *undo* batch (a crash during a rollback) isn't resumed: run the rollback or undo again, which skips what is already undone by identity.
- [x] **K-4.8 Undo** · M
  - **Done when:**
    - `journal.undo` builds inverse plans for whole batches or single entries.
    - It checks **identity**: it skips the entry on a mismatch and warns when only the content changed.
    - Undoing a Trash restores the file.
    - Tests cover undo after the user modified, moved or deleted the file.
  - **Notes (for K-4.4 and K-4.10):**
    - Code: `Executor::undo(batch, Select::Batch | Select::Operations(&[seq]), request) -> UndoReport { batch, skipped, warnings }` on a `completed` or `partial` batch (`NotUndoable` otherwise); the builder is `executor::Undoer` (`undo.rs`). Tests: `crates/kipple-engine/tests/undo.rs`. The undo runs as a batch of kind `undo` (`source_ref` = the batch undone); the original batch is left as a record. Rename-back of a Rename is a Rename (so a case-only one goes through a temporary name); a Trash is undone by `Trash::restore` (the `restore` step, a journal entry of kind `move`), which never replaces: `conflict` if the name is taken, `not_found` if emptied from the Trash.
    - Per operation: same file where the batch left it (identity) = undone; edited = undone with `UndoWarning { content_changed }`; moved, deleted = `UndoSkipReason::NotFound`; replaced = `IdentityMismatch`; deleted for good = `PermanentlyDeleted`; Trash with no recorded place = `LocationUnknown`. Undoing twice does nothing harmful (what is back is skipped). K-4.10: texts for `UndoSkipReason::code()`, a "changed since" warning, and a History action that calls `undo` per batch or per entry.
- [x] **K-4.9 Replace, retry & skipped report** · S
  - **Done when:** Replace in a conflict becomes a journaled `Trash(existing)`, `plans.retry(batch_id)` works for skipped entries, and skipped entries are grouped by reason code.
- [x] **K-4.10 History & feedback UI** · M
  - **Done when:**
    - The History timeline (grouped by day, filterable by source) has Undo per batch and per entry.
    - The toast has **Undo**.
    - The recovery banner works.
    - The skipped-files banner has Show files and Retry.
    - Manual "Move to Trash" works from Browse via the dry-run dialog.
    - The **no-Trash consent dialog** requires typing `delete N`.
  - **Notes:**
    - Commands (`app/src-tauri/src/history.rs`): `history_list(before?, sources, limit)` (newest first, counted by operation: the `to_temp` half of a case-only rename isn't counted), `history_entries(batch_id)` (names, never paths; `operation` is what Undo takes), `history_undo(batch_id, operations?)` → `UndoReportView` (the undo batch's report, what was left alone with `undo.skip.<code>`, how many were edited since), `recovery_list`, `recovery_resume(batch_id)`, `recovery_rollback(batch_id)`. They run like `plans_apply`: off the main thread, `BatchProgress`, then the touched Locations are scanned again. `StateDb::batches_page` (kipple-index) filters by kind and status.
    - **Startup reconcile is wired** (`PlansState::reconcile` in `lib.rs` setup, before the first apply): batches a crash left `running` become `interrupted`.
    - Undo, Resume and Roll back use `ApplyRequest::manual()` (no size limit: the user already said yes to those files) and never delete for good: a resumed Trash on a drive without one is skipped as `no_trash_on_volume`. Resume needs the plan the batch was made from: a plan closes 30 minutes after it was made (`PLAN_TTL`), so after a later restart Resume says `plan_expired` and the UI points to Roll back.
    - UI: `features/history/` (timeline, filter, per-batch and per-file Undo), `features/feedback/` (toast with Undo and Show files, skipped-files banner with Retry, recovery banner, `⌘/Ctrl Z` = Undo of this session's last batch), `features/plans/TrashDialog.tsx` (Browse → selection → `plans_trash` in K-7.1's shared `PlanDialog` + `usePlanFlow` → `plans_apply` with progress; placeholder and offline Items can't be trashed). `PlanDialog` now has the no-Trash consent step for any plan (`summarise` counts `noTrash` apart; `onApply(resolution, deletePermanently)`; "Continue" when only such files are left). `features/plans/codes.ts` maps `apply.error.*` and `undo.skip.*` (issues stay `plan.issue.*`). Rename, Tidy and Move report their batches to the toast too: K-7.1's "done" status line in Browse is gone (`MoveNoticeBar` keeps Cut, "needs a folder" and picker errors).
    - **Not done:** Browse has single selection, so manual Trash takes one Item at a time (the dialog and command take many). Conflict resolutions for Retry are not asked in the UI. The no-Trash consent shows count and size but not the drive's name (`no_trash_on_volume` has no params). An interrupted Undo stays `interrupted` (dismiss hides the banner; undoing the original again finishes it). Not run in a real window (jsdom tests only).

---

## Slice 5: Detectors & cleanup UI (→ M5)

- [x] **K-5.1 Detector framework** · M
  - **Done when:**
    - Detectors **stream** over SQL-backed iterators and never load the whole index.
    - Candidates are stored with a reason code, parameters, confidence and reclaimable bytes.
    - Marks are applied as a filter, and detectors re-run when the index changes.
  - **Notes:** `kipple_core::detect` (pure rules, reason codes, `Thresholds`), `kipple_index` (`IndexDb::for_each_row` with a `RowScan` per detector, `stage_candidates` + `replace_candidates`, `candidates`, `candidate_summary`), `kipple_engine::detect` (`detect`, `detect_all`). Details in ARCHITECTURE §7.3. A run replaces its detector's candidates in the enabled, online Locations in one transaction; offline Locations keep theirs, hidden by the query. The staging table is a plain table, not a temp one (temp tables are in memory on this connection: 1M staged candidates cost ~100 MB). **Only one run per detector at a time:** the staging table is shared, so the app must not run two `detect` jobs together (de-duplicate like `scan.start`).
  - **Result (M-series Mac, release, 1M files, machine under load average 30–80, so 2–4× slower than the K-2.6 numbers):** `kipple-cli bench --files 1000000` now ends with a hash + detect phase (1 file in 100 gets content, 50 variants, so 10k files form 50 duplicate groups; "now" is 3 years ahead, so all 990k empty files and 12k empty folders are candidates: the worst case for candidate writes). All 8 detectors over 1.04M rows: **10.5 s and 17.4 s** in two runs (1.01M candidates stored), per detector 0.5–1 s for the indexed scans, 2.5–3.3 s `archive_extracted` (a lookup per archive), 3.9–8.6 s `empty_file` (990k inserts), 1.8–2.6 s `empty_dir` (a directory listing per candidate). **Peak memory 135 MB before and after** the hash and detect phases: streaming holds nothing.
  - **Left for later tasks:**
    - **Wiring in the app** (shared files, not touched here): after a scan's enrich slices end, queue `hash::hash_slice` jobs (`Priority::Hash`, no volume: they read files on any Location; chain slices like enrich, `HashSummary::next`), then one `detect_all` job; re-run after the Location set or online state changes, after a mark is cleared (`marks::clear_mark`), and when thresholds change (K-8.2). `DetectConfig` takes the user's `Thresholds` and `KeepRule`.
    - Error codes `detect_index_failed`, `detect_state_failed`, `detect_cancelled`, `hash_index_failed`, `hash_cancelled`, `mark_item_not_found`, `mark_index_failed`, `mark_state_failed` are only logged; they need locale keys once shown.
    - Not indexed: `download_incomplete` filters `ext IN (…)` with a table scan (~0.5 s at 1M rows). An `ext` index would need a schema bump.
    - Review fixes (schema 5): candidate pages seek in `candidate_rank` / `candidate_detector_rank` (no sort per page), groups by `candidate_group`, folder marks by `item_dir_file_id`; `detect_in(.., Some(locations), ..)` re-runs the per-Location detectors for the Locations a scan changed (one SQL scan of their rows each; duplicates always run over every online Location, a `GROUP BY` over the full hashes); hash slices read at background I/O priority (`kipple_platform::BackgroundIo`: macOS `IOPOL_THROTTLE`, Linux idle I/O class, Windows background mode).
    - Not verified: Windows and Linux runs of the new tests and the InstalledApps adapters (clippy checks pass for both targets; CI runs the contract tests). An empty folder the walker never listed (unreadable) is rejected by the disk check, so it is never suggested.
- [x] **K-5.2 Duplicates** · M
  - **Done when:**
    - Duplicates are found via size groups → quick hash (first + last 64 KiB) → full BLAKE3 hash, run as hash jobs.
    - Duplicate groups get a suggested copy to keep, with selectable rules (oldest, shortest path, in Documents).
    - Files are **re-hashed at apply time**.
  - **Notes:** `kipple_engine::hash` (`hash_slice`, `readable_scope`, `quick_hash`, `full_hash`, `confirm_full_hash`). Lazy as in ARCH §7.1 step 6: a size nobody shares is never opened; quick hash = BLAKE3 of the size + first and last 64 KiB (files up to 128 KiB are read whole and get both hashes); the full hash only where quick hashes collide. Placeholders are never opened (the port is asked again before each read and the file is opened without recall); a hash is stored only if the file's size, mtime and ctime still match the index; files below 1 KiB are not compared. The apply-time re-hash is `hash::ConfirmDuplicates`, an `executor::TrashCheck` the app passes to `PlanStore::with_trash_check`: right before a stored duplicate candidate goes to the Trash, the copy its group keeps and the candidate are both re-read (`confirm_full_hash`); a mismatch skips the step as `content_changed` with reason `duplicate_keep_changed`, `duplicate_keep_missing`, `duplicate_changed` or `duplicate_unconfirmed`. Hard links (same volume + file ID) count as one copy. Groups are staged like candidates (`duplicate_group_stage`) and published by `replace_candidates`, so a cancelled run leaves none. `IndexDb::set_group_keep` switches the kept copy (the resolver). The hashes are cleared by the rescan that sees a change (K-2.6).
  - **Keep rules:** `KeepRule::{InDocuments (default), Oldest, ShortestPath}`; `engine::detect::keep_for_group(index, group, rule)` answers a rule switch in the resolver. A pinned copy is always the original.
  - **Not verified:** the volume limit for hash jobs. A hash job spans all Locations, so it takes no volume slot; run one at a time.
- [x] **K-5.3 Old installers + `InstalledApps` port** · M
  - **Done when:** the `InstalledApps` adapters work on all three OSes, and the `installer_old` detector uses both "app appears installed" and "installer for another OS".
  - **Notes:** port `InstalledApps::installed_apps() -> Vec<InstalledApp {id, name, version}>` (fake: `FakeInstalledApps`). macOS: bundle ID, name and version from `Contents/Info.plist` in `/Applications`, `~/Applications` and one folder level below. Windows: `Uninstall` keys of HKLM (64- and 32-bit views) and HKCU through `windows-sys` (no new crate); entries without a `DisplayName`, system components and updates are skipped. Linux: dpkg `status`, `rpm -qa` (only where rpm's database is), Flatpak app folders, `.desktop` files. Installers are matched to apps by whole words (`kipple_core::detect::installer_matches_app` over `AppKeys`, built once per run: versions and words like `setup`/`arm64` ignored, a 4-letter minimum): the same words → high, only some words shared (`Adobe.dmg` vs "Adobe Acrobat Reader") → medium. Age is the K-2.8 age (`max(last_used, modified)`), so an installer opened in the last 30 days isn't old. Linux `rpm -qa` is killed after 15 s; macOS reads at most 1 MiB of an `Info.plist`. `installer_old` needs an installer of at least 30 days that either matches an installed app (high confidence) or is for another OS (medium); an installer for this OS with no installed app is left alone. Not verified on Windows and Linux hardware (clippy for both targets passes).
- [x] **K-5.4 Other MVP detectors** · M
  - **Done when:** `archive_extracted`, `download_incomplete` (age + no longer changing), `empty_file` / `empty_dir` (**never mountpoints, location roots or offline locations**), `large_old` and `screenshot_old` all work with configurable thresholds.
  - **Notes:** thresholds (`Thresholds`, defaults): installers 30 days, partial downloads idle 24 hours (`.crdownload .part .download` high, `.tmp` medium), empty files and folders 7 days old (hidden files and `.gitkeep`/`__init__.py` low confidence), `large_old` 500 MB (decimal, as Settings and the UI count) and 365 days (medium with an OS last-used signal, low with only the modified time), screenshots 30 days. Settings (K-8.2) must expose them. `archive_extracted` wants a non-empty sibling folder of the same name (`foo.tar.gz` → `foo`; `.iso` is no archive here); a zip's listing (names + sizes, read from its central directory, `engine::archive_listing`) is compared with the folder: all there → high, something missing or another size → no candidate (a partial extraction), not a zip or unreadable → low. `empty_dir`: see ARCH §7.3 (disk check; never a mount point, Location root or offline Location).
- [x] **K-5.5 Marks** · S
  - **Done when:** pinned and never-suggest marks (file, folder, detector) are stored by identity, survive moves, and `marks.set | clear` work.
  - **Notes:** `kipple_core::marks` (`MarkSet`), `StateDb::{set_mark, clear_mark, clear_target, marks, update_mark_path}` on the existing `mark` table (no migration), `kipple_engine::marks::{set_mark, clear_mark, marks}`. `marks.set(item_id, kind, scope)` takes an Item ID (`MarkRequest::File | Folder | Detector`); a folder mark covers the Item's folder (or the Item when it is one). Setting a mark deletes the stored candidates it covers at once; clearing one needs a new `detect` run. Folder marks are resolved to the folder's current path by file ID at each run (a full table scan, only when the folder isn't where the mark last saw it) and the mark remembers the new path.
- [x] **K-5.6 Overview screen** · M
  - **Done when:** the kipple meter, detector cards, the space-saved card with sparkline, the Trash reminder, recent History and the recovery banner match `design.html`.
  - **Wired (app `analysis.rs`, `cleanup.rs`):** a Location whose enrich pass reached its end is analysed: requests gather for 2 s, then hash slices (`Priority::Hash`, a job each) and one `detect_in` run over the Locations that changed, one run at a time; the scan controls pause, resume and cancel it, and changing thresholds or the keep rule (Settings `keep_rule`), clearing a mark or `detectors_run` runs everything again. Events `DetectorsProgress {phase: idle|waiting|hashing|detecting, done, total}` and `DetectorsFinished {outcome, failure}`; `detectors_status`. Commands: `candidates_summary` (every detector, 0 included, + totals), `candidates_query(detector?, cursor?, limit?)` (rows carry their `ItemView`, reason params as ICU params), `duplicates_groups(after?, limit?)` / `duplicates_group(id)` (copies with `ItemView`, `keep`, `in_documents`), `duplicates_keep(group_id, item_id)` (keeps and pins that copy, `marks::keep_copy`, so a later run keeps it too), `marks_set(kind, target: {scope: file|folder, item_id} | {scope: detector, detector})`, `marks_clear(id)`, `marks_list`. An apply rescans what it touched, which drops the trashed Items' candidates and analyses again.
  - **IPC the UI needs (K-5.6..K-5.9):** `candidates.summary` = `IndexDb::candidate_summary()` (count and bytes per detector, offline Locations excluded); `candidates.query(detector?, cursor)` = `IndexDb::candidates` (item ID, detector, confidence code, reason code + params JSON, reclaim bytes, group ID; biggest first; the UI loads the Item with `items.get`; a placeholder Item is shown disabled); `duplicates.groups(page)` / `duplicates.group(id)` = `duplicate_groups`, `duplicate_group` + `group_members`; `duplicates.keep(group, rule)` = `engine::detect::keep_for_group`; `marks.set | clear | list`; `plans.cleanup(item_ids)` (K-4.4) takes the candidate Item IDs the user chose. Reason params are `{age_days, size, copies, keep (Item ID), target, idle_days}`: the locale strings take them as ICU parameters. Reclaimable total for the meter = sum of `candidate_summary`.
  - **Notes:** `features/overview/` (`OverviewScreen`, `useOverview`). Greeting by part of the day; the hero has the kipple meter (reclaimable bytes from `candidates_summary` as a share of `scanned_totals`, the files and bytes of enabled online Locations, OS metadata left out), "Kipple found in N files" and "Review cleanup" (opens Cleanup on All); "all clean" with the happy hen when nothing was found, the nesting-hen empty state when nothing was scanned. A card per detector that found something (icon, name, bytes, files), each opening Cleanup on its chip (`CleanupScreen initialDetector`, carried in the Shell's navigation). Space saved since the first counted day, files tidied, and a sparkline of the running total over the last 30 days (K-5.9). The Trash reminder (`trash_usage`): its size when known; without it (macOS without Full Disk Access) a generic reminder once Kipple has trashed something. The latest three History batches with Undo (through `useFeedback`) and "See all". The recovery banner is the global one above every screen. Applies, undos and recovery refetch `["stats"]`; a scan refetches the scanned totals. Onboarding quick wins (`useQuickWins`) now come from `candidates_summary` (the four biggest detectors), each row opening Cleanup on its chip. Tests: `OverviewScreen.test.tsx`, `App.test.tsx` (card → chip), `Onboarding.test.tsx` (quick wins → chip). Not done: the detector cards have no confidence eggs (confidence is per candidate; the summary has none per detector), and no "Quick triage" button (no triage mode in the MVP). Not verified: the look against `design.html` in a running app (jsdom only).
- [x] **K-5.7 Cleanup screen** · L
  - **Done when:**
    - Detector chips, the candidate list (reason + confidence eggs + size), the preview pane (reason box, metadata, Never suggest) and the action bar work.
    - The **dry-run dialog** shows a per-detector summary.
    - The **Trash reminder** appears after applying.
    - Placeholder rows are disabled.
  - **Notes:** `app/src/features/cleanup`. Chips across the top (DESIGN.md §7; `design.html` draws a side list) filter by detector, "All" first; a selection spans chips, so the dry run (the shared `PlanDialog`, with a `details` slot) has a line per detector from the selected rows minus what the plan left out. Keep pins the selection (`marks_set pinned`), the preview's Never suggest marks the file; Delete/Backspace in the list opens the dry run. After applying, the K-4.10 toast with Undo (and its skipped banner for what was left out), then the reminder (`TrashReminder`): what went and that the space comes back once the Trash is emptied. The status line follows `DetectorsProgress`. Keyboard (K-5.7 polish, feeds K-8.5): the list is a multi-select `listbox` with `aria-activedescendant` like Browse; arrows, Home, End, Page Up/Down move the current row (the preview follows), Enter ticks it (Space is Quick look per §11, so it doesn't tick), Ctrl/⌘A ticks all shown; outside text fields and other dialogs, K keeps, P never suggests and Delete/⌫ trashes what is ticked, else the current row, which then moves on. No modifier, so ⌘/Ctrl K stays Search. Below 1100 px window width the preview is a modal drawer (Radix Dialog, `aria-modal`): a click or Space opens it, Escape, Space or its close button closes it, and the focus returns to the list. A row's accessible name is what it shows plus hidden commas and the confidence (no `aria-label`), so it holds the visible text (WCAG 2.5.3, axe `label-content-name-mismatch`); e2e: `app/e2e/scan.spec.ts`, `app/e2e/cleanup.spec.ts`.
- [x] **K-5.8 Duplicate resolver UI** · M
  - **Done when:** copies are shown side by side with a Keep marker, the keep rule can be selected, and bulk resolve works across groups.
  - **Notes:** `app/src/features/cleanup/DuplicateResolver.tsx`, the Duplicates chip of Cleanup. "Keep this one" calls `duplicates_keep` (switches the kept copy and pins it, so later runs keep it; not offered for a placeholder, which the last check before trashing can't read). The keep rule is Settings `keep_rule`: changing it runs the detectors again, and copies the user kept stay kept. Bulk resolve: tick groups (or all groups loaded so far) and their extra copies go to the Trash in one cleanup plan; at apply each is re-hashed against the copy kept (K-5.2). Keyboard: the groups are an ARIA `grid` with one tab stop (a row per group: its check box, then a cell per copy); arrows, Home and End move the focus, Space ticks a group, Enter/Space presses "Keep this one", and on a copy K keeps it and P never suggests it. The focus stays on the cell after a keep. The button's name is "Keep this one: <file>", starting with its visible label (WCAG 2.5.3).
- [x] **K-5.9 Stats** · S
  - **Done when:** `stat_daily` is written by the executor, and the "space saved" and "files tidied" counters work.
  - **Notes:** the Executor adds a batch's counts to `stat_daily` in the same transaction that finishes the batch (`StateDb::finish_batch_counted`), so an interrupted batch counts nothing until it is resumed, and then once. Day = the user's local day (`kipple_core::time::local_day` with `kipple_platform::local_utc_offset_secs()`, the zone now; `Executor::with_utc_offset` for tests). A done Trash or permanent delete adds `files_trashed` and its bytes to `bytes_reclaimed`; a restore takes them back; a done Move / Rename adds `files_moved` / `files_renamed`, an Undo of it subtracts (an Undo of an Undo adds again); the rollback of an interrupted batch counts nothing; folders don't count. "Space saved" = `bytes_reclaimed` (the space comes back once the Trash is emptied, which the Trash reminder says), "files tidied" = trashed + moved + renamed. Commands: `stats_summary(days)` (totals, first day, the recent days for the sparkline; never below zero on screen), `scanned_totals` (files and bytes of enabled online Locations, the meter's whole), `trash_usage` (bytes and items, `null` without Full Disk Access on macOS). Tests: `crates/kipple-engine/tests/stats.rs` (local day, undo, every crash point resumed or rolled back), `app/src-tauri/src/stats.rs`. Not done: `location_size_daily` is still not written (no UI needs it in the MVP).

---

## Slice 6: Rename (→ M6)

- [x] **K-6.1 Rename engine** · M
  - **Done when:**
    - These steps work: replace (plain/regex), prefix/suffix, sequence, case, date tokens (`{created}`, `{modified}`, `{exif.date}`), trim, normalise and change extension.
    - The engine is a pure function.
    - **Property tests** cover no collisions after validation, stability, and extensions being preserved.
  - **Notes:** `kipple_core::rename` (`Step`, `rename()`, `operations()`); step JSON is tagged `{"type": "replace" | "remove" | "prefix" | "suffix" | "sequence" | "case" | "date" | "trim" | "normalise" | "extension", …}`. Regex uses the `regex` crate (linear time, size-limited; added to the core allowlist in `xtask layering`); `{created}`-style tokens are the `date` step (`%Y %y %m %d %H %M %S`), not text tokens in a prefix. The time zone is the caller's `utc_offset_secs` (core reads no clock or zone). A name nobody changes keeps its form (macOS NFD); a changed one is written NFC. Rows are in item order; the counter follows that order. A row with any issue is skipped, and a skipped row keeps its old name, so whoever wanted that name is skipped too (`duplicate_in_batch`). A swap or loop (`a`→`b`, `b`→`a`) is refused as `rename_cycle`: a batch makes no temporary names. `RenameRow.order` puts a row after the one whose old name it takes (`a`→`b`, `b`→`c` runs `b` first).
- [x] **K-6.2 Preview & plan** · S
  - **Done when:** `rename.preview` is debounced and returns new names plus issues, and `plans.rename` creates the plan.
  - **Notes (preview and `plans_rename` both done; the original K-4.4 hand-off notes follow):** Tauri command `rename_preview(item_ids, steps, utc_offset_minutes)` → `RenamePreview { rows, step_errors, apply_count, skip_count }`; the I/O (group by folder, volume rules, folder listing) is `kipple_engine::rename::preview`. The UI debounces (about 50 ms) and sends its zone offset (`-new Date().getTimezoneOffset()`; one offset for all dates, so a date across a DST change can be an hour off). Error codes: `rename_folder_unreadable`, `rename_too_many_items`. An Item that can't be acted on now (`item_not_found`, `item_offline`, `item_outside_location`, `item_missing`) is a skipped row with that issue, and the plan leaves the same Items out: both load the batch through `item_access::looked_up_items` (EXIF dates in one `items_meta_by_ids` query), so their numbers agree. The UI refuses a plan whose operation count isn't the preview's "Rename N" (`rename_preview_stale`) and fetches the preview again after every apply. **K-4.4:** `plans.rename(item_ids, steps)` must re-run the same `preview` (never trust a UI preview), refuse a plan while `step_errors` is not empty, load each item's `Source` from the index, and build the plan from `kipple_core::rename::operations(&sources, &rows)` (applied rows only, already in run order). The Validator and the Executor still re-check everything; a case-only row (`case_only`) needs the two-step rename. Rows with issues are the "skip M" count.
- [x] **K-6.3 Rename UI** · M
  - **Done when:**
    - The step pipeline supports drag to reorder.
    - The live before → after table highlights the changed part.
    - **Conflict and invalid-name rows** are marked.
    - The action bar reads "Rename N, skip M".
  - **Notes (UI done):** Rename screen in `app/src/features/rename`; Browse sends the listed Items through `BrowseScreen`'s `onRename` (there is no multi-select yet, so "Rename the N listed files" sends what Browse has loaded). Apply goes through `usePlans` (`plans_rename`, then `plans_apply`; a `plan_needs_confirmation` answer opens a dialog). Issue and step-error codes have locale strings in `messages.ts` (written out so the catalog test sees them). The original notes: the UI needs a locale string per issue code: `invalid_name` problems (`empty`, `dot_name`, `illegal_char` {char}, `reserved_name` {name}, `trailing_dot`, `trailing_space`, `too_long` {max}, `path_too_long` {max}, `not_unicode`, `not_normalised`), `duplicate_in_batch`, `exists_in_folder`, `missing_date`, `rename_cycle`; and per step error code (`empty_find`, `bad_regex`, `bad_date_format`, `bad_extension`). Highlight the changed part by diffing `old_name` and `new_name` in the UI. The preview returns every row, so a 10k table needs virtualisation. Sequence start/step/digits are numbers in `StepView`.
- [x] **K-6.4 Presets** · S
  - **Done when:** `config/rename-presets.json` has a versioned schema, presets can be saved and loaded, and "Holiday photos" ships as a built-in example.
  - **Notes (done):** `rename_presets_list|save|delete` (`app/src-tauri/src/rename_presets.rs`); built-in presets are stable IDs the UI words (`rename.preset.<id>`); the file keeps entries a newer Kipple wrote. A preset is a name plus `Vec<kipple_core::rename::Step>` (serde, tagged by `type`; every field but the tag may be defaulted, so old presets keep loading when a step gains an optional field). Add a `version` and migrate on load. "Holiday photos" can be `date` (exif_date, `%Y-%m-%d`, start, `_`) + `replace` + `sequence` (3 digits, end) with `case` as needed. A preset never stores paths or item IDs.
- [x] **K-6.5 Single inline rename** · S
  - **Done when:** `F2` / `Enter` renames inline, with the extension protected and live OS validation.
  - **Notes:** `F2` opens a rename bar under the list (`InlineRename`), not an editor inside the row, so `ItemViews` stays untouched; `Enter` still opens the file in Browse. It sends a `set` step (stem only) through `rename_preview` for live checks and `plans_rename` + `plans_apply` to apply. Moving the editor into the row is a later polish.

---

## Slice 7: Move & tidy (→ M7)

- [x] **K-7.1 Same-drive moves** · M
  - **Done when:**
    - `plans.move(item_ids, dest_ref)` works within a volume, and moves to another drive are refused with a clear message.
    - Drag & drop and cut/paste work in Browse.
    - The destination dialog returns tokens.
    - Moves can be undone.
  - **Notes (K-7.1):** `plans_move(item_ids, destination)` (`kipple_engine::plans::move_operations`; app `PlansState::move_items`) takes a `DestinationRef`: `{kind: "item", id}` (a folder row in Browse), `{kind: "location", id}` (a Location's root, for a drop on the sidebar; enabled and online only) or `{kind: "token", token}` from `destinations_pick()` (the OS folder dialog, run in Rust; the token is valid for an hour and keeps the folder as a `PlatformFacts` destination root, also at apply time). A move to another drive is refused with `move_cross_volume` (and the Validator's `cross_volume_not_supported` still guards apply); an item already in the folder or that holds it is left out (`already_there`, `move_into_itself` in `skipped`). Undo: the Executor records each move's `undo_json`; `Executor::undo` puts every file back (test `a_move_can_be_undone_and_every_file_goes_back` in `app/src-tauri/src/plans.rs`). UI: `features/move/MoveProvider.tsx` (mounted in `App.tsx`) runs drag & drop (rows drag; folder rows and sidebar Locations take drops; the drag carries Item IDs only, as `application/x-kipple-items`), cut and paste (`⌘/Ctrl X`, `⌘/Ctrl V` in Browse: into the selected folder, else the Location Browse shows) and "Move to…" (`destinations_pick`). All go through the generic dry-run dialog `features/plans/PlanDialog.tsx` + `usePlanFlow.ts` (summary, issues by code `plan.issue.*`, one Keep both / Replace / Skip choice for all conflicts, left-out list, confirmation, progress) that other plan kinds can reuse. The Tauri window's file-drop handler is off (`disable_drag_drop_handler`): Windows only delivers HTML5 drag events without it. **Not done:** the result is a status line in Browse (`MoveNoticeBar`), not the toast with **Undo**: K-4.10 (History, toast, an undo command) replaces it; there is no app command for undo yet. Browse has single selection, so a move takes one Item from the UI (the command takes many).
- [x] **K-7.2 Tidy planners** · M
  - **Done when:** the "Sort Desktop by type", "Archive Downloads by year/month" and "Photos by date taken" presets produce plans.
  - **Notes (planners done in `kipple_core::tidy`; wiring waits for K-4.4):** `tidy::plan(Preset, &[TidyItem], &TidyContext) -> TidyPlan { operations, preview: TidyTree, skipped }`, a pure function (decisions are in the module docs). Presets: `sort_by_type`, `archive_by_date`, `photos_by_date_taken`. Only loose files directly in the Location root are moved; everything lands in a new or existing sub-folder of the root, so a re-run plans nothing. Operations are all `CreateDir`s (parent first), then `Move`s, in path order. Type folder names are text on disk and come from `TidyContext.category_folders` (one locale name per `TypeCategory`; a category without a name is skipped), date folders are `YYYY/MM` numbers. Archive uses the modified date, photos the EXIF date taken; a photo without one is skipped (never guessed). A taken destination is never overwritten or renamed: the item is skipped as `destination_taken`.
  - **K-7.1 / K-4.4 (`plans.tidy(preset_id, location_id)`) must:** load the Location's index items (files directly in the root) into `TidyItem` (`taken` is `media.taken_at`; `in_use` from the Restart Manager on Windows, else false), list the entries up to 3 levels below the root into `existing` (index items or a folder listing; without them collisions are only caught by the Validator), fill `category_folders` from `locales/` (add a key per category code, e.g. `tidy.folder.<code>`), `rules`/`case_sensitive`/`normalises` from the volume, `protected` from the protected paths, and `utc_offset_secs` like the rename preview. Build a `PlanKind::Tidy` plan from `operations` (the Validator and Executor re-check everything). Same volume is guaranteed by construction; an item on another volume (a mount point below the root) is skipped as `other_volume`.
  - **Calling the store (K-4.4 is on `mvp`):** the wiring command (`plans.tidy`) maps the result as `PlansState::build(PlanKind::Tidy, plan.operations, &locations, skipped)` (`skipped`: map each `Skipped` to a `SkippedItem` with its reason code) (`PlanStore::build(kind, operations, facts)` in kipple-engine; it returns `PlanError::Empty` when `operations` is empty, so show "nothing to tidy" from `plan.skipped` first). `plan.preview` (the `TidyTree`) is not stored: return it from the command next to the `PlanView`, or recompute it from the same inputs.
  - **K-7.3 (UI) must:** show `preview` (`TidyTree`: folder names, `is_new`, file names, counts; no paths) and a locale string per `SkipReason` code: `not_a_file`, `hidden`, `placeholder`, `os_metadata`, `protected`, `in_use`, `not_in_root`, `other_volume`, `wrong_type`, `missing_date`, `no_folder_name`, `destination_taken`. The skipped list is by item index into the items the planner got, so the plan store must keep that mapping to show names. The "dry run" is just the preview; nothing runs before the user applies.
- [x] **K-7.3 Tidy UI** · M
  - **Done when:** preset cards, a **folder-tree preview** of the result, and dry run + apply work.
  - **Notes:** `plans_tidy(location_id, preset, folders, utc_offset_minutes) -> TidyPreview { plan: Option<PlanView>, folders, moves, skipped }` in `app/src-tauri/src/tidy.rs`. The UI sends the type folder names of its language (`tidy.folder.<category>` in `locales/`: text on disk, so not a backend code); the planner validates them. The dry run stores a plan (`plan: None` when nothing moves); apply is `plans_apply(plan.id)` and any new dry run, discard or leaving the screen calls `plans_discard`. The preview folders come flat in tree order with `depth` (the screen is an ARIA tree), file names are capped at 200 per folder, left-out items are grouped by reason code with up to 20 names (`tidy.skip.<code>`). The planner reads the index only (`items_in`, 3 levels below the root), so it needs a finished scan; photos read the date taken from each image's metadata. `in_use` is not asked yet (Windows Restart Manager is K-4.2's `Facts`); the Validator and Executor still refuse a locked file. The screen shows no per-code messages for plan issues or apply errors yet (K-4.9/K-4.10 add `issue.*` and `apply.error.*`): it shows the count of blocking issues and the report counts.
    - **Counts are of files** (fix after K-8.7 found "Tidied 9 files" for 5 files into 4 new folders): `OpKind::is_folder_step` (CreateDir, and RemoveEmptyDir, the Undo of one) marks a folder made or removed on the way. The Executor's `BatchReport` and `BatchProgress` count the other operations; a folder step that isn't done still makes the batch `partial`. History's `batches_page` counts the same way (`EntryCounts.files` is `HistoryBatch.op_count`). The journal still has every step, and the Undo of a step whose folder stays (not empty) shows in History's details.

---

## Slice 8: Hardening & release (→ M8 · v0.1.0)

- [x] **K-8.1 Onboarding** · M
  - **Done when:** the four steps work (welcome → pick locations, including the sync-root notice → permissions guide per OS → first scan → quick wins), and it is skippable and resumable.
  - **Notes:** the step is `settings.json` key `onboarding` (`welcome|locations|permissions|scan|quick_wins|done`, set through `settings_set`; not in an exported config). A missing key means a first launch, so "Remove all Kipple data" starts onboarding again; Settings → About has "Run setup again". The app renders nothing until the settings are read (no flash of the shell), and shows the shell when they can't be read. `locations_defaults` says which user folders exist (inside home, not home itself) and which lie in a sync root, so the folders that exist start checked, a missing one (Linux Music) is hidden, and the sync-root notice shows before anything is added. "Continue" adds or switches the default folders to match the checkboxes, which starts their scans: on macOS the TCC folder prompts appear while the permissions guide explaining them is on screen. Permissions port (`kipple_platform::Permissions`, `permissions_status`, `permissions_open_settings(pane)` with a fixed URL list in Rust): macOS Full Disk Access = can `~/.Trash` be listed (the TrashUsage check; only needed for the Trash size), Windows Controlled Folder Access = the policy or Defender `EnableControlledFolderAccess` value is 1 (block), Linux `Unsupported`. A scan that found unreadable folders is rerun when the user continues from the guide. **Quick wins** (`features/onboarding/useQuickWins.ts`) come from `candidates_summary` since K-5.6; until the detectors found something the step says suggestions show up in Cleanup. Not done or verified: the executor still gets Controlled Folder Access as off (K-4.4 note); the Windows registry read, the `windowsdefender://threat/` link and the macOS System Settings links were not tried on a real machine (no UI run).
- [x] **K-8.2 Settings** · M
  - **Done when:**
    - Language, theme, launch at login, thresholds and locations can be set.
    - The **update check toggle** is there (off-path for MVP; v1 wires the updater, which must stay off in portable mode: `portable::is_portable`).
    - Config export/import works, and imported rules are disabled.
    - **Remove all Kipple data** works.
  - **Notes:** `settings.json` keys: `language` (`system|en|nl`), `launch_at_login`, `update_check` (stored only; shown off and refused in portable mode), `thresholds` {`installer_age_days` 30, `screenshot_age_days` 30, `large_file_mb` 500 (decimal MB), `large_old_months` 12} (the detectors' defaults; `stale_months` was dropped until the Stale facet exists, an old key is ignored), each clamped to 1..=100000. **Detectors (K-5.x): read `settings::load(..).thresholds` (`settings::Thresholds`); no detector config type existed on mvp, so rename or move the struct freely but keep the keys.** `settings::update(path, |s| ..)` is the only way to write settings (read-modify-write under a lock, so theme and the rest don't overwrite each other). Commands: `settings_get`, `settings_set(patch)`, `get_locale` (now honours the language setting; the UI re-asks after a change), `config_export`, `config_import` (Rust opens the dialogs), `data_remove_all(confirmation)` (token `remove-all-kipple-data`; the UI also asks for a typed word). Launch at login uses `tauri-plugin-autostart` 2.5.1 (MIT/Apache, passes cargo-deny; no webview permission is granted, only Rust calls it). Config import stores every rule under `settings.rules` with `enabled: false` (v1 rules engine owns that key). Remove all data deletes the config, data, cache and log folders (`own_data::OwnDirs`), refuses any folder that is, or contains, the home folder, then restarts. It does not remove the OS login entry on failure paths; it disables it first. Not verified: autostart on Windows/Linux, the restart after removal, and the native dialogs (no UI run).
- [x] **K-8.3 Diagnostics export** · S
  - **Done when:** a `.zip` contains the logs, version, OS and **redacted settings**, with an opt-in to include paths, and a test proves redaction.
  - **Notes:** `diagnostics_export(include_paths)` writes `info.json`, `settings.json`, `locations.json` and `logs/*` (7 newest files, last 2 MB each) to a zip the user picks. By default every string and key in the settings is scrubbed with the same HMAC salt as the logs (`<path#..>` tags match across files) and the OS user name becomes `<user>`; Locations show id, kind, enabled and online only. With the opt-in, settings and Location paths are as stored; logs keep their tags either way. `zip` 9.10.0 (deflate only) was chosen because 2.x has an advisory that cargo-deny rejects.
- [x] **K-8.4 Performance & memory pass** · M
  - **Done when:** every target in FUNCTIONAL_PLAN §0 is measured on all three OSes (100k / 1M files, search, preview, idle memory), with regressions tracked by a nightly benchmark.
  - **Notes:** numbers, margins and how to update the baseline: [PERFORMANCE.md](PERFORMANCE.md).
    - **Accepted for v0.1.0** (owner, 2026-12-28): the 1M results that are over target below, and what is still not measured.
    - `kipple-cli bench` covers every headless target: scan, `optimize`, rescans, enrich with last-used, browse pages (8 filters x 8 sorts, a 30-page walk), search, thumbnails (the app's chain: OS, then own decoder, through the cache), plan validate/build of 10,000 ops, preview open (backend: checks, token, first response, for text/PNG/PDF/video), hashing, detectors, peak memory. `--trash N` trashes N files into the **real Trash** through the Executor and undoes it (off by default; the nightly uses 1,000).
    - `.github/workflows/bench-nightly.yml`: nightly 100k on the three runners, by hand 100k or 1M and an idle-memory job (real app, release, portable mode, window open; `scripts/bench/idle-memory.sh`/`.ps1`). `cargo xtask bench-compare` (unit-tested) compares with `bench/baseline.json`: times fail past 3x and +50 ms, peak memory past 1.5x and +32 MB, and a key that met its §0 target in the baseline fails when it no longer does. No entry for an OS/size: report only, and it prints the entry to paste. The 100k entries are the three runners' own numbers (nightly run 50628011366); the first macOS entry, seeded from the laptop, failed that nightly on hashing, which runs under background I/O and is throttled on a busy runner disk (PERFORMANCE.md, "Hashing on the runners").
    - M3 Max, 100k: first scan 2.9 s, rescan 0.30 s, worst browse page 26 ms, common search 16 ms, preview backend 2 ms, peak 143 MB. 1M (6.4 min total): first scan 29 s, rescan 5.2 s, peak 145 MB.
    - **Over target at 1M:** a type filter sorted by name takes 140 to 200 ms for its first page (clustered names make the 8,000-row window miss, then every match is sorted); common-word search sorted by name 160 to 170 ms (known since K-2.2). Not fixed: composite `(type_category, sort key, id)` indexes would, at a disk and scan-write cost; needs a decision.
    - **Fixed:** Browse kept every loaded page (≈ 320 bytes per row, so ≈ 320 MB for a fully scrolled 1M list). Now `maxPages: 10` with fetching back: each page param remembers the previous one and its row offset (`useItems.ts`, `useItems.test.tsx`); rows outside the window draw empty until loaded. The details panel and keyboard selection lose an Item whose page was dropped; "Rename listed" means the loaded rows.
    - Trash of 1,000 files (laptop): 1.1 s; the Undo 6.8 s. Idle memory (laptop, window open, one run): 163 MB RSS. §0's "idle in the tray" can't be measured until the tray exists (v1); spike S8 numbers stand in for it.
    - Runners, 100k (macOS / Windows / Linux): first scan 2.9 / 23.9 / 2.1 s, rescan 0.79 / 3.4 / 0.58 s, worst browse page 57 / 33 / 33 ms, preview backend 22 / 5 / 15 ms, all within §0. Idle memory with the window open: 221 / 337 / 591 MB RSS, 71 / 109 / 389 MB private (Linux renders in software). Trash of 1,000 on Windows: 140 s, the Recycle Bin is listed around every move (PERFORMANCE.md, "Trash").
    - Runners, 1M (macOS / Windows / Linux, run 50630410406): first scan 69 / 200 / 14 s, worst browse page 277 / 354 / 151 ms, common search 204 / 243 / 124 ms, preview backend 10 / 6 / 6 ms, peak 210 / 140 / 123 MB. Over target: browse and common search on all three, and macOS peak memory (budget 150 MB, cause not known).
    - Still open, not measured because not headless: webview rendering (pdf.js, video start, row layout), selection latency, cold cache.
- [x] **K-8.5 Accessibility pass** · M
  - **Done when:** keyboard-only walkthroughs of all MVP flows work, screen-reader labels are in place (VoiceOver, NVDA, Orca smoke tests), axe checks run in Playwright, and contrast is re-verified.
  - **Notes:**
    - **Automated** (`pnpm -C app test`, `pnpm -C app e2e`, Chromium and WebKit):
      - axe on every screen the specs visit, strict: WCAG 2.2 A/AA and axe's best practices (landmarks, one h1, heading order), in the light and the dark theme (`e2e/support/axe.ts`). Covers onboarding, Overview, Browse, Cleanup and the duplicate resolver, the preview overlay, Rename, Tidy, History, the Trash dry run and the no-Trash consent, the recovery banner and the toast.
      - Contrast: `src/styles/tokens.test.ts` computes every text pair of DESIGN.md §3.3 from `tokens.css` (≥ 4.5:1, focus ring and strong borders ≥ 3:1), both themes. Fixed: `--text-faint` (2.7–3.6:1, the sidebar's "LOCATIONS" heading) and, in light, `--comb-soft` and `--sage-soft` (comb and sage text on them were 4.4:1). DESIGN.md §3.3 has the new values and ratios.
      - Keyboard (`e2e/keyboard.spec.ts`): Skip to content, `?` and Ctrl/Cmd shortcuts; Browse → Delete → dry run → Escape → focus back on the list, from the button → Cancel → focus back on the button, confirm → focus on the list → toast Undo; the no-Trash consent (opens on Keep files, Escape cancels); Rename from the search to Rename; Tidy (presets, tree, Move, Tidy again); History filters, Details and a per-file Undo; Settings switches, theme, a dialog; onboarding to the quick wins with Back. Every Tab stop must show the 2 px `--focus` ring; dialogs must trap Tab and Shift+Tab.
      - Structure (`e2e/structure.spec.ts`): one banner, sidebar with the Sections navigation, and main per screen, one h1 naming it, no skipped heading level; the toast is a polite `status` region that exists, empty, before it announces anything.
    - **Fixed by the walkthroughs:** every `Modal` dropped the focus on `<body>` when it closed (Radix returns it to a `Dialog.Trigger`, and none of them has one): it now returns to what opened it, or the screen's title if that is gone. Option+Tab (WebKit's Tab for buttons) left a dialog for Radix's invisible focus guard: `Modal` loops it. Tidy's presets were `role="radio"` with a Tab stop each and no arrows, and `disabled` while previewing (losing the focus): one Tab stop, arrows choose, `aria-disabled`; after Move the focus went to `<body>`: it goes to Tidy again, and back to the presets after a discard. The theme's radios (Radix toggle group) only moved the focus with the arrows: they choose now. Rename's button was `disabled` once applied, dropping the focus: `aria-disabled`. Browse gives the focus back to the files when the selected file's buttons go. A "Skip to content" button is the shell's first Tab stop.
    - **Signed off for v0.1.0** (owner, 2026-12-28): the part for people below; no per-screen-reader results are recorded here.
    - **Left for people** (not automatable here): VoiceOver (macOS), NVDA (Windows) and Orca (Linux) smoke tests on the real app: are names, the toast and progress announced, does the Cleanup row summary read well, does the onboarding title announce per step. And macOS with the system's "Keyboard navigation" off: plain Tab only reaches fields and lists in WKWebView (Option+Tab reaches all); setting `WKPreferences.tabFocusesLinks` in the shell would make Tab reach every control, not done.
    - **Not fixed, noted:** Browse's "Selected file" toolbar stays for a selection that went (trashed, moved), with Open/Reveal/Rename enabled, and its buttons are each a Tab stop although it is `role="toolbar"` (APG: one stop with arrows). Error toasts use the same polite region as the others.
- [x] **K-8.6 Dutch translation complete** · S
  - **Done when:** all keys are translated and **reviewed by a native speaker** (Flemish and Dutch wording checked), and the pseudo-locale pass shows no clipping.
  - **Notes:** signed off by the owner for v0.1.0 (2026-12-28). The Storage screen's Dutch strings were added the same day.
- [x] **K-8.7 E2E suite** · M
  - **Done when:**
    - Playwright (with an IPC mock) covers scan → review → trash → undo, batch rename with a conflict, tidy, and recovery.
    - `tauri-driver` smoke tests run on Windows and Linux.
  - **Notes:**
    - `pnpm -C app e2e` (Playwright 1.66, Chromium and WebKit; CI job `e2e`). The specs in `app/e2e/*.spec.ts`: the first scan from onboarding, then review in Cleanup → Move to Trash → Undo; the duplicate resolver (keep the other copy, trash, undo); Move to Trash from Browse → toast Undo; the no-Trash typed consent; batch rename with a conflict (`exists_in_folder`, skipped); tidy by type → Undo from History; History filter + Undo of one file; recovery Roll back and Resume. The fake works out the cleanup candidates from its files (old installers, old screenshots, empty files, duplicates by a content tag; marks and the kept copy hide them) and sends `detectors-finished` after every scan and batch, like the backend's analysis run.
    - The IPC fake (`app/e2e/fake/`) is a stateful model behind `@tauri-apps/api/mocks`' `mockIPC`. `Handlers` is a full record over the bindings' `commands`: a command added, removed or retyped fails `tsc -p e2e` (part of `typecheck` and `build`). `fake/bindings.test.ts` (Vitest) checks that every command is found by name and that its args come in parameter order. Only the `e2e` Vite mode loads it; `e2e/check-bundle.mjs` proves `dist/` has none of it (run by `build`) and that the e2e build has it.
    - axe-core (`@axe-core/playwright` 4.14, MPL-2.0) checks every screen the specs visit; strict since K-8.5 (see there). Fixed here: the Rename "Add a step…" select had no name. The rest it found was fixed in K-8.5 (contrast) and K-5.7 (`label-content-name-mismatch` on Cleanup's rows and "Keep this one").
    - Found by the suite: "Sort by type" moving 5 files into 4 new folders said "Tidied 9 files" (toast, History, recovery banner). Fixed under K-7.3: reports count files. Onboarding's quick wins (`useQuickWins`) still return nothing although `candidates_summary` exists now (K-5.6 was to wire it).
    - `tauri-driver` smoke (`app/e2e/smoke/tauri-driver.mjs`, no WebDriver library): the debug build's main window shows the onboarding welcome or Overview. CI job `tauri-driver` on ubuntu-latest (WebKitWebDriver under xvfb) and windows-latest (msedgedriver of the installed WebView2's version). Linux ran locally in Docker (Ubuntu 24.04 and 26.04, arm64; 26.04 renamed the driver package to `webkitgtk-webdriver`); Windows only runs in CI. First Windows run (WebView2 158, Windows Server 2025): msedgedriver's `POST /session` timed out with "DevToolsActivePort file doesn't exist" although the app had started; the job now logs msedgedriver verbosely and the smoke dumps processes, DevToolsActivePort files and the app log. Second run: the browser process had wry's arguments but none of msedgedriver's `WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS` (no `--remote-debugging-port`): wry always sets `AdditionalBrowserArguments` through the API, which wins. Debug builds on Windows now pass the variable on with wry's defaults (`app/src-tauri/src/webview_args.rs`); release builds never read it.
- [ ] **K-8.8 Release v0.1.0** · S
  - **Done when:** the README has screenshots (both themes), the privacy statement is shipped, the install guide is linked, the changelog is written, the checksums and attestations are verified, and **installs have been tested by hand on a clean machine for each OS**.

---

## Added before the release

- [x] **Storage map** (FUNCTIONAL_PLAN §7) · M
  - **Done when:** the Storage section shows how full each disk is and what takes the space per folder and type, opens folders level by level, and a file or folder goes to the Trash through the dry run.
  - **Notes:** `IndexDb::storage_level` / `storage_disks` (`crates/kipple-index/src/storage.rs`) add up the index at query time, without a schema change; `kipple_platform::disk_space` asks the OS; commands `storage_level` and `storage_disks` take IDs only. Online-only files count with 0 bytes. OS metadata, switched-off and offline Locations are left out. The 40 biggest entries are shown and the rest is summed. **Known limits:** an app bundle counts with the size of its folder entry, not its contents (the scan doesn't look inside); a hard link counts each time; on macOS the free space leaves out purgeable space.

- [x] **Visible preview** · S: the Browse preview panel is open by default with a Preview button; a file in the storage map opens its preview.
- [x] **Apps screen** (FUNCTIONAL_PLAN §9a, ADR-0009) · M
  - **Done when:** on macOS, Windows and Linux the Apps section lists the installed apps with their size and what starts with the computer, without changing anything.
  - **Notes:** `crates/kipple-platform/src/os/apps.rs` (the rules over text are tested on every OS), commands `apps_list`, `apps_sizes`, `apps_startup`, `apps_reveal`, `apps_open_settings` (app IDs only). **Known limits:** last use only on macOS; macOS login items registered by newer apps can't be read, nor every switch in System Settings; a part of an app that can't be read is left out of its size; Microsoft Store apps aren't listed; app data and caches aren't counted; a Linux package with several menu entries shows once.
- [x] **Delete permanently, biggest files, heavy apps** (ADR-0002 §5, FUNCTIONAL_PLAN §7 and §9a) · M
  - **Done when:** the Trash dialog offers "Delete permanently" behind a typed count; Storage lists the 50 biggest files of a level, to pick and delete together; Apps shows which apps use the most memory and processor time now.
  - **Notes:** `ApplyRequest::permanent_delete_all`, `IndexDb::storage_biggest`, `crates/kipple-platform/src/os/activity.rs` (`sysinfo`), command `apps_activity`. **Known limits:** a folder whose permanent delete fails halfway keeps what is left and is reported as failed; memory that processes share counts for each; some system processes of other users can't be read.

- [x] **Why is my disk full?, and any folder from the sidebar** (ADR-0009, FUNCTIONAL_PLAN §9a) · M
  - **Done when:** Storage opens on the known caches with their size and what happens without them; one or all go through the dry run to the Trash (or are deleted permanently), with Undo; caches that Kipple doesn't know, or that only their own app can clean up, are shown without a button; what grew since an earlier look is listed; "Add folder…" is in the sidebar.
  - **Notes:** `crates/kipple-platform/src/os/caches.rs` (the rules), `app/src-tauri/src/space.rs` (`space_overview`, `plans_caches`), `PlansState::reach` (the exception), `space.json` in the app data dir (looks at least 12 hours apart). **Known limits:** Docker on macOS isn't shown (macOS asks before an app may look in another app's container); command-line tools such as npm aren't seen while they run; caches moved with an environment variable aren't found; Windows has no list of unknown caches.

- [x] **Your disk never gets full again, part 1** (ADR-0006, ADR-0009, FUNCTIONAL_PLAN §9a) · M
  - **Done when:** Kipple measures twice a day while it runs; Overview says when the disk is full at this pace (or that it can't know yet), what grew most, and has the known caches that can go now ready for the dry run.
  - **Notes:** `app/src-tauri/src/outlook.rs` (`space_outlook`, `forecast`: what was used a day over the last 60 days without the large clean-ups (over 1% of the disk between two looks), from 7 days and 5 looks on; `watch`: the clock is checked every 15 minutes, a missed look is made up once, one folder at a time at background I/O priority, not before onboarding is done, and it stops when the user opens Storage), `space.json` (180 looks), `OutlookCard.tsx`. **Known limits:** nothing is measured or said while Kipple is closed; only the disk with the home folder has a forecast; a large file that comes and goes counts as use, so the date can be too early.

- [x] **Your disk never gets full again, part 2: the menu bar / tray icon** (ADR-0004, ADR-0006, FUNCTIONAL_PLAN §8) · M
  - **Done when:** with "Keep Kipple in the menu bar" on (off by default; in Settings and on the Overview card), closing the window leaves Kipple in the menu bar or tray, still measuring; its menu says what is free and when the disk is full, and opens Kipple, opens the clean-up, or quits.
  - **Notes:** `app/src-tauri/src/tray.rs`, `lib.rs` (`open_main_window`, `ExitRequested`; the webview is destroyed, not hidden, spike S8), `keep_in_tray` in the settings, texts in `locales/<lang>/tray.json`. The login entry starts with `--background`: no window when the icon is on. **Known limits:** a login entry made before this change still opens the window until it is switched off and on; a Linux desktop without tray support shows no icon (starting Kipple again opens its window).
  - **Part 3:** a weekly notification (needs `tauri-plugin-notification`).

- [x] **Close an app from the Apps screen** (ADR-0009, FUNCTIONAL_PLAN §9a) · S
  - **Done when:** each app in "What makes your computer busy now" that is the user's own has "Close"; the app is asked, "Force close" shows only when it stays open; the system, the desktop, other users' programs and Kipple have no button and are refused in the backend.
  - **Notes:** `crates/kipple-platform/src/os/activity.rs` (`close_app`: `NSRunningApplication.terminate` on macOS, `taskkill` on Windows, SIGTERM on Linux and for macOS programs without a window; `of_the_system`), `apps_close`, `CloseDialog.tsx`. **Known limits:** programs with one name close together (every `node`); on Linux an app rarely asks to save; a Linux desktop part that isn't on the list has a button.

- [x] **A developer's folder doesn't slow Kipple down** (ARCHITECTURE §7.1) · S
  - **Done when:** `node_modules`, Cargo's and Maven's `target`, `.venv`, `Pods` and the like are one Item with their total size; what older scans indexed inside them goes, and the index file gets its space back.
  - **Notes:** `is_generated` and `Walk::total` in `crates/kipple-engine/src/scan.rs`, `IndexDb::shrink`. Measured on a real `~/DEV`: 1.87 million Items, 92% of them generated. **Known limit:** files inside such a folder aren't found by Search or shown in Browse (it opens in the file manager, like an app).

- [x] **What fills your whole disk** (ADR-0009, FUNCTIONAL_PLAN §9a) · M
  - **Done when:** "Why is my disk full?" opens with the biggest things on the whole disk, hidden folders too, each with a sentence on what it is and a button that shows it in the file manager; what is left out is said with its size.
  - **Notes:** `crates/kipple-platform/src/os/disk_parts.rs` (the parts and the known names), `app/src-tauri/src/disk.rs` (`space_disk`, `space_disk_reveal`), `disk.json` in the app data dir (counts for a day). It only shows: nothing here can be deleted. **Known limits:** folders that macOS asks about first (Pictures, other apps' containers such as Docker Desktop's, `.Trash`) are only in "can't see", unless they are a Location; a part in several folders shows its first one in the file manager; a Location counts with the file sizes in the index, the other parts with what they take on the disk, so the sum is an estimate.

- [x] **Clean up containers** (ADR-0010, FUNCTIONAL_PLAN §9a) · M
  - **Done when:** "Why is my disk full?" shows per container engine what can go safely (build cache, images without a name, cache volumes that nothing uses), removes it after a confirmation that names it, and only counts what can hold data.
  - **Notes:** `crates/kipple-platform/src/os/containers.rs` (the rules over `docker system df`), `app/src-tauri/src/containers.rs` (`containers_look`, `containers_clean`). **Known limits:** only engines with a context of the `docker` tool in a usual place (no Podman); an engine that isn't running is only named; sizes are the engine's own and share layers, so less can come free; only Colima is told to give the space back at once.
- [x] **Keep my disk clean** (ADR-0006, ADR-0010, FUNCTIONAL_PLAN §9a) · M
  - **Done when:** one switch, off by default, makes Kipple say when more than the user's limit can be cleaned up, when something grew fast, or when the disk is almost full; nothing is removed by itself.
  - **Notes:** `app/src-tauri/src/keep_clean.rs`, settings `keep_clean` and `clean_limit_gb`, `keep_clean.json` in the app data dir (one message a week, an almost full disk once a day), `tauri-plugin-notification`. **Known limits:** it watches only while Kipple runs; a message has no button.

## After the MVP (v1 backlog, not broken down yet)

Rules engine + recommended rules + review inbox · watch mode · similar images · versions check · holding area · cross-drive moves (copy → verify → trash) · tray + schedules + notifications · tags · quick triage · archive previews, extract & compress · right-click menu integration (spike S7) · network drives / NAS · hidden-files toggle · smart folders · built-in help · "What's new" · **auto-update** · high-contrast theme · **PC performance** (FUNCTIONAL_PLAN §9a, ADR-0009): disk space & forecast, app storage, app leftovers, app caches, startup apps, heavy apps.
