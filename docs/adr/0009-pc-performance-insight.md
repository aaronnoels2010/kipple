# ADR-0009: PC performance as insight and control, not a "PC booster"

- Status: Accepted
- Date: 2026-12-28

## Context
The first plan excluded everything about PC performance ("not a system cleaner"): cache cleaning, startup items and "speed up your PC". Testing the MVP showed that people want to take control of the whole computer, not only of loose files: what fills the disk, what starts by itself, and what uses the memory. Tools that promise speed often do harm (registry cleaners, RAM boosters) and make claims they can't prove.

## Decision
PC performance is in scope from **v1**. The MVP doesn't change.
- Kipple **measures and explains**: disk space and its forecast, storage per app, startup apps, heavy apps.
- Kipple **removes files only through a Plan** (ADR-0002): app leftovers and known, rebuildable caches are cleanup candidates that go to the Trash and can be undone.
- Kipple **closes a running app only when the user says so** (changed 2026-12-28, the user asked for it; the first decision was never to stop a process). It asks the app first, so the app can offer to save (on Linux few apps do; the dialog says to save first); force is a second, separate choice after the app stayed open. The platform refuses the system's own programs, the desktop, another user's programs, and Kipple with what it started, when the list is made and again when it closes. Never by itself, never as a "speed up" of many apps at once.
- Kipple **changes nothing else**: it doesn't edit startup items or change system settings. It opens the system's own screen for that.
- Never: registry cleaning, RAM boosting, or performance scores and claims without a measurement.
- Each OS source (installed apps, startup items, process list) is a platform port with "unsupported" as a valid answer (ADR-0005).

## Consequences
- Detectors need to read app data and cache folders that are protected paths today. That needs a narrow exception per known app, designed and tested before the first detector is built. Until then the protection stays as it is.
  - *Built (2026-12-28):* `kipple-platform/src/os/caches.rs` names the exact folders per app that it rebuilds, never the app's whole folder (JetBrains keeps the local history beside its caches). Only a plan of nothing but those folders gets the exception, for those folders alone. They are looked up again, and the app must not run, both when the plan is made and when it is applied (and again on Resume). *Accepted:* an app that starts during the clean-up isn't noticed, and tools that run inside another program (npm, Yarn, pip, Homebrew) aren't seen: these caches are rebuilt or downloaded again, so the worst case is a failed command to run again.
- macOS needs Full Disk Access for a complete view of app storage. Without it, Kipple shows what it could not read.
- A forecast needs history, so Kipple has to store the free space and folder sizes over time.
- The list of known caches needs upkeep, and an app missing from it is only shown, never offered for cleanup.
