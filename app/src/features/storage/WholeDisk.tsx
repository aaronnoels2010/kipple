// SPDX-License-Identifier: GPL-3.0-or-later
// "The whole disk" (FUNCTIONAL_PLAN §9a, ADR-0009): the biggest things on it, hidden folders too,
// what each one is in plain words, and how much Kipple can't say anything about.
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { FolderSearch, RefreshCw } from "lucide-react";
import { FormattedMessage, useIntl } from "react-intl";

import { commands, type DiskPartView } from "../../bindings";
import { IconButton } from "../../components/IconButton";
import { formatBytes } from "../../i18n/format";
import { formatDate } from "../browse/format";
import { BackendError } from "../browse/useItems";
import { SPACE_KEY } from "./CleanDialog";

const KEY = [...SPACE_KEY, "disk"];

/** What each kind is, and whether it can go. */
const WHAT: Record<string, string> = {
  folder: "disk.what.folder",
  hidden: "disk.what.hidden",
  app_data: "disk.what.appData",
  containers: "disk.what.containers",
  packages: "disk.what.packages",
  dev_tools: "disk.what.devTools",
  ai_models: "disk.what.aiModels",
  phone_backups: "disk.what.phoneBackups",
  apps: "disk.what.apps",
  system: "disk.what.system",
};
/** The parts without a name of their own. */
const NAMES: Record<string, string> = { apps: "disk.name.apps", system: "disk.name.system" };

async function measure(again: boolean) {
  const result = await commands.spaceDisk(again);
  if (result.status === "error") throw new BackendError(result.error.code);
  return result.data;
}

export function WholeDisk() {
  const intl = useIntl();
  const client = useQueryClient();
  const disk = useQuery({ queryKey: KEY, queryFn: () => measure(false), staleTime: Infinity });
  const again = useMutation({ mutationFn: () => measure(true), onSuccess: (view) => client.setQueryData(KEY, view) });
  const reveal = useMutation({
    mutationFn: async (part: DiskPartView) => {
      const result = await commands.spaceDiskReveal(part.key);
      if (result.status === "error") throw new BackendError(result.error.code);
    },
  });
  const busy = disk.isFetching || again.isPending;
  const used = disk.data?.used ?? 0;
  const biggest = disk.data?.parts[0]?.bytes ?? 0;

  return (
    <section aria-labelledby="space-disk" className="grid gap-2 rounded-lg border border-border bg-surface p-3.5 shadow-1">
      <div className="flex flex-wrap items-center gap-2">
        <h2 id="space-disk" className="me-auto font-semibold">
          {disk.data ? (
            <FormattedMessage id="disk.title.used" values={{ used: formatBytes(intl, used), total: formatBytes(intl, disk.data.total ?? 0) }} />
          ) : (
            <FormattedMessage id="disk.title" />
          )}
        </h2>
        {disk.data && (
          <span className="text-[12.5px] text-muted">
            <FormattedMessage id="disk.measured" values={{ date: formatDate(intl, disk.data.measured_at ?? 0) }} />
          </span>
        )}
        <IconButton label={intl.formatMessage({ id: "disk.again" })} icon={RefreshCw} disabled={busy} onClick={() => again.mutate()} />
      </div>
      <p role="status" className={busy ? "text-muted" : "sr-only"}>
        {busy && <FormattedMessage id="disk.measuring" />}
      </p>
      {!busy && (disk.isError || again.isError) && (
        <p role="alert" className="rounded-md bg-comb-soft px-3 py-2 text-comb">
          <FormattedMessage id="disk.error" />
        </p>
      )}
      {reveal.isError && (
        <p role="alert" className="rounded-md bg-comb-soft px-3 py-2 text-comb">
          <FormattedMessage id="apps.showFailed" />
        </p>
      )}
      {disk.data && (
        <>
          <ul className="grid gap-1.5">
            {disk.data.parts.map((part) => {
              const known = NAMES[part.kind];
              const name = part.name || (known ? intl.formatMessage({ id: known }) : part.kind);
              return (
                <li key={part.key} className="flex items-center gap-3">
                  <span className="grid min-w-0 flex-1 gap-0.5">
                    <span className="flex gap-3">
                      <span className="min-w-0 flex-1 truncate font-medium" title={name}>
                        {name}
                      </span>
                      <span className="tabular-nums">{formatBytes(intl, part.bytes ?? 0)}</span>
                    </span>
                    <span aria-hidden className="h-1.5 overflow-hidden rounded-full bg-surface-2">
                      <span className="block h-full rounded-full bg-yolk" style={{ width: `${(100 * (part.bytes ?? 0)) / (biggest || 1)}%` }} />
                    </span>
                    <span className="text-[12.5px] text-muted">
                      <FormattedMessage id={WHAT[part.kind] ?? "disk.what.hidden"} />
                    </span>
                  </span>
                  <IconButton label={intl.formatMessage({ id: "disk.show" }, { name })} icon={FolderSearch} onClick={() => reveal.mutate(part)} />
                </li>
              );
            })}
          </ul>
          <p className="text-[12.5px] text-muted">
            <FormattedMessage
              id="disk.rest"
              values={{ smaller: formatBytes(intl, disk.data.smaller ?? 0), unseen: formatBytes(intl, disk.data.unseen ?? 0) }}
            />
          </p>
        </>
      )}
    </section>
  );
}
