# ADR-0010: Container clean-up through the engine's own tool, and watching without acting

- Status: Accepted
- Date: 2026-12-28

## Context
On a developer's computer, container engines (Docker Desktop, Colima, …) can take more space than anything else. From the outside it is one disk file, so a Plan (ADR-0002) can't clean it up: only the engine can, and it has no Trash. The same disk can hold databases.

People also want the disk to stay clean without thinking of it. FUNCTIONAL_PLAN §6 says that nothing automatic may ever delete permanently.

## Decision
- Kipple asks the **`docker` tool**, from the usual install folders, and only engines behind a local socket. It never talks to an engine on a server.
- **Rules decide what is safe**, not the user's guess and not an AI: the build cache, images without a name that no container uses, and unused volumes whose name says that they are a package manager's or compiler's cache. Volumes called "…-target" are offered, but not picked beforehand. **Every other volume is only counted.**
- This is the one clean-up outside a Plan. In its place: the user confirms a list of exactly what goes, told that it can't be undone; the rules are applied again right before it goes; and removal is never forced, so the engine refuses what is in use.
- **"Keep my disk clean" watches and says**, with a notification at most once a week (once a day when the disk is almost full). It is off by default, removes nothing, and names no folder in the message, because others can read a notification.

## Consequences
- What is removed is in no history and has no Undo. The log has only the size.
- The confirmation is the window's: the backend checks what may go, not that the dialog was shown. More images can have lost their name between the look and the clean-up; they go too.
- A cache volume is known by its name only. Someone who keeps data in a volume called "…-gocache" loses it; the confirmation shows the names for that reason.
- A build that runs during the clean-up can fail.
- Colima's disk only shrinks after `fstrim` inside it, so Kipple runs that after a clean-up.
- The app gets a new dependency, `tauri-plugin-notification` (Apache-2.0 or MIT). Only Rust can send a message.
