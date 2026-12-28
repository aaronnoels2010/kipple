// SPDX-License-Identifier: GPL-3.0-or-later
import { useQuery } from "@tanstack/react-query";

import { type Coded, commands } from "../../bindings";
import { BackendError } from "../browse/useItems";

async function unwrap<T>(call: Promise<{ status: "ok"; data: T } | { status: "error"; error: Coded }>): Promise<T> {
  const result = await call;
  if (result.status === "error") throw new BackendError(result.error.code);
  return result.data;
}

/** Measuring reads every app's folder: not on every visit of the screen. */
const SIZES_FRESH_MS = 30 * 60_000;

/** The list asks the system about every app; the refresh button asks again. */
const LIST_FRESH_MS = 60_000;

/** How often the running apps are looked at, only while the screen is open and visible. */
const ACTIVITY_EVERY_MS = 3000;

export function useActivity() {
  return useQuery({
    queryKey: ["activity"],
    queryFn: () => unwrap(commands.appsActivity()),
    refetchInterval: ACTIVITY_EVERY_MS,
    gcTime: 0,
  });
}

export function useApps() {
  const apps = useQuery({ queryKey: ["apps", "list"], queryFn: () => unwrap(commands.appsList()), staleTime: LIST_FRESH_MS });
  const sizes = useQuery({
    queryKey: ["apps", "sizes"],
    queryFn: () => unwrap(commands.appsSizes()),
    enabled: apps.data?.some((a) => a.measurable) ?? false,
    staleTime: SIZES_FRESH_MS,
    gcTime: SIZES_FRESH_MS,
  });
  const startup = useQuery({ queryKey: ["apps", "startup"], queryFn: () => unwrap(commands.appsStartup()), staleTime: LIST_FRESH_MS });
  return { apps, sizes, startup };
}
