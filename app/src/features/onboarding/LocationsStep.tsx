// SPDX-License-Identifier: GPL-3.0-or-later
// Onboarding step 1: which folders Kipple manages. The user folders that exist start checked
// (FUNCTIONAL_PLAN §1); "Continue" adds or switches them to match, which starts their scans.
// Other folders come from the native dialog only, opened by Rust (ADR-0007).
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { CloudUpload, FolderPlus, X } from "lucide-react";
import { useState } from "react";
import { FormattedMessage, useIntl } from "react-intl";

import { type Coded, commands, type DefaultFolder, type LocationView } from "../../bindings";
import { IconButton } from "../../components/IconButton";
import { DEFAULT_FOLDERS, LocationError } from "../../screens/LocationsCard";
import { LOCATIONS_KEY, useLocations } from "../browse/useLocations";
import { PRIMARY, SECONDARY, type StepProps, StepFrame } from "./StepFrame";

type Result = { status: "ok" } | { status: "error"; error: Coded };
const UNKNOWN: Coded = { code: "unknown", params: {} };

function useDefaultFolders() {
  return useQuery({
    queryKey: ["locations", "defaults"],
    queryFn: async () => {
      const result = await commands.locationsDefaults();
      if (result.status === "error") throw new Error(result.error.code);
      return result.data;
    },
  }).data;
}

/** The checked folders: the user's own clicks over what the Locations already say (a resumed
 * onboarding shows a switched-off folder unchecked), over "checked" for a folder not added yet. */
function useChoices(locations: LocationView[] | undefined) {
  const [clicked, setClicked] = useState<Partial<Record<DefaultFolder, boolean>>>({});
  const checked = (folder: DefaultFolder) =>
    clicked[folder] ?? locations?.find((l) => l.kind === folder)?.enabled ?? true;
  const toggle = (folder: DefaultFolder) => setClicked((c) => ({ ...c, [folder]: !checked(folder) }));
  return { checked, toggle };
}

const isDefault = (kind: string) => DEFAULT_FOLDERS.some((d) => d.folder === kind);

export function LocationsStep({ next }: StepProps) {
  const intl = useIntl();
  const client = useQueryClient();
  const defaults = useDefaultFolders();
  const { data: locations } = useLocations();
  const { checked, toggle } = useChoices(locations);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<Coded>();

  const offered = DEFAULT_FOLDERS.flatMap(({ folder, label }) => {
    const info = defaults?.find((d) => d.folder === folder);
    return info?.available ? [{ folder, label, inSyncRoot: info.in_sync_root }] : [];
  });
  const others = (locations ?? []).filter((l) => !isDefault(l.kind));
  const syncs = offered.some((f) => f.inSyncRoot && checked(f.folder)) || others.some((l) => l.in_sync_root);
  const anything = offered.some((f) => checked(f.folder)) || others.length > 0;

  /** Runs one change at a time; stops at the first error and shows it. */
  const run = async (change: () => Promise<Result>): Promise<boolean> => {
    const result = await change().catch((): Result => ({ status: "error", error: UNKNOWN }));
    if (result.status === "error") setError(result.error);
    return result.status === "ok";
  };
  const reload = () => client.invalidateQueries({ queryKey: LOCATIONS_KEY });

  /** Runs `work` with the buttons disabled, then reloads the Locations. */
  const busyWhile = async (work: () => Promise<boolean>) => {
    setBusy(true);
    setError(undefined);
    const ok = await work();
    await reload();
    setBusy(false);
    return ok;
  };
  const addOther = () => busyWhile(() => run(() => commands.locationsAddViaDialog()));
  const removeOther = (id: number) => busyWhile(() => run(() => commands.locationsRemove(id)));

  /** Makes the Locations match the checkboxes, then moves on. */
  const confirm = async () => {
    const ok = await busyWhile(async () => {
      for (const { folder } of offered) {
        const location = locations?.find((l) => l.kind === folder);
        const want = checked(folder);
        const change =
          want && !location
            ? () => commands.locationsAddDefault(folder)
            : location && location.enabled !== want
              ? () => commands.locationsSetEnabled(location.id, want)
              : undefined;
        if (change && !(await run(change))) return false;
      }
      return true;
    });
    if (ok) next();
  };

  return (
    <StepFrame
      step="locations"
      title={<FormattedMessage id="onboarding.locations.title" />}
      actions={
        <button type="button" className={PRIMARY} disabled={busy || !defaults || !anything} onClick={() => void confirm()}>
          <FormattedMessage id="onboarding.continue" />
        </button>
      }
    >
      <p className="max-w-[56ch] text-muted">
        <FormattedMessage id="onboarding.locations.body" />
      </p>
      <ul className="grid gap-1 rounded-lg border border-border bg-surface p-2 shadow-1">
        {offered.map(({ folder, label, inSyncRoot }) => (
          <li key={folder} className="flex items-center gap-3 rounded-md pr-2 hover:bg-surface-2">
            <label className="flex min-h-9 flex-1 cursor-pointer items-center gap-3 px-2">
              <input
                type="checkbox"
                className="size-4 accent-yolk"
                checked={checked(folder)}
                disabled={busy}
                onChange={() => toggle(folder)}
              />
              <FormattedMessage id={label} />
            </label>
            {inSyncRoot && <SyncBadge />}
          </li>
        ))}
        {others.map((location) => (
          <li key={location.id} className="flex min-h-9 items-center gap-3 px-2">
            <span className="min-w-0 flex-1 truncate font-mono text-xs" title={location.path}>
              {location.path}
            </span>
            {location.in_sync_root && <SyncBadge />}
            <IconButton
              label={intl.formatMessage({ id: "locations.remove" }, { name: location.path })}
              icon={X}
              className="text-muted hover:text-text"
              disabled={busy}
              onClick={() => void removeOther(location.id)}
            />
          </li>
        ))}
      </ul>
      <div>
        <button type="button" className={SECONDARY} disabled={busy} onClick={() => void addOther()}>
          <FolderPlus size={16} strokeWidth={1.9} aria-hidden="true" />
          <FormattedMessage id="locations.add" />
        </button>
      </div>
      {syncs && (
        <div role="note" className="flex gap-3 rounded-md bg-sky-soft px-4 py-3 text-text">
          <CloudUpload size={20} strokeWidth={1.9} aria-hidden="true" className="mt-0.5 shrink-0 text-sky" />
          <p>
            <span className="block font-semibold">
              <FormattedMessage id="onboarding.locations.syncTitle" />
            </span>
            <FormattedMessage id="onboarding.locations.syncBody" />
          </p>
        </div>
      )}
      {error && <LocationError error={error} />}
    </StepFrame>
  );
}

function SyncBadge() {
  return (
    <span className="inline-flex shrink-0 items-center gap-1 rounded-full bg-sky-soft px-2 text-xs text-sky">
      <CloudUpload size={12} strokeWidth={1.9} aria-hidden="true" />
      <FormattedMessage id="locations.syncRoot" />
    </span>
  );
}
