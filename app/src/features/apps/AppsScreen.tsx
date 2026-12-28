// SPDX-License-Identifier: GPL-3.0-or-later
// The Apps screen (FUNCTIONAL_PLAN §9a, ADR-0009): the space each app takes, when it was last
// used where the system knows, and what starts with the computer. Kipple changes nothing here:
// it shows where an app is, or opens the system's own settings.
import { useQueryClient } from "@tanstack/react-query";
import { AppWindow, ExternalLink, FolderSearch, RefreshCw } from "lucide-react";
import { type ReactNode, useState } from "react";
import { FormattedMessage, useIntl } from "react-intl";

import { type AppsPane, type AppView, commands, type StartupView } from "../../bindings";
import { EmptyState } from "../../components/EmptyState";
import { IconButton } from "../../components/IconButton";
import { formatBytes } from "../../i18n/format";
import { currentOs } from "../../shell/platform";
import { formatDate } from "../browse/format";
import { ActivityCard } from "./ActivityCard";
import { APP_SORTS, type AppSort, isUnused, sortApps, total, UNUSED_MONTHS, withSizes } from "./model";
import { useApps } from "./useApps";

const CARD = "rounded-lg border border-border bg-surface shadow-1";
const BUTTON =
  "inline-flex h-[34px] items-center gap-2 rounded-md border border-border bg-surface px-3 font-semibold shadow-1 hover:bg-surface-2 disabled:opacity-50";

export function AppsScreen() {
  const intl = useIntl();
  const client = useQueryClient();
  const { apps, sizes, startup } = useApps();
  const [sort, setSort] = useState<AppSort>("size");
  const [unusedOnly, setUnusedOnly] = useState(false);
  const [failed, setFailed] = useState(false);
  /** Runs a command that only asks the system to show something. */
  const show = async (call: Promise<{ status: string }>) => {
    const result = await call.catch(() => ({ status: "error" }));
    setFailed(result.status === "error");
  };
  const openPane = (pane: AppsPane) => void show(commands.appsOpenSettings(pane));

  if (apps.isError) {
    return (
      <p role="alert" className="rounded-md bg-comb-soft px-3 py-2 text-comb">
        <FormattedMessage id="apps.error" />
        <button type="button" onClick={() => void apps.refetch()} className="ms-3 font-semibold underline">
          <FormattedMessage id="locations.retry" />
        </button>
      </p>
    );
  }
  if (!apps.data) {
    return (
      <p role="status" className="text-muted">
        <FormattedMessage id="apps.loading" />
      </p>
    );
  }
  if (apps.data.length === 0 && !startup.data?.length) {
    return (
      <div className="grid flex-1 place-content-center">
        <EmptyState hen="nesting" title={<FormattedMessage id="empty.apps.title" />} body={<FormattedMessage id="empty.apps.body" />} />
      </div>
    );
  }

  const now = Date.now();
  const all = withSizes(apps.data, sizes.data);
  const unused = all.filter((a) => isUnused(a, now));
  const knowsUse = all.some((a) => a.last_used !== null);
  const filtered = unusedOnly && knowsUse;
  const shown = sortApps(filtered ? unused : all, sort);
  const measuring = sizes.isLoading;
  const os = currentOs();
  /** What `list` takes together: not before it is measured. */
  const size = (list: AppView[]) => {
    const { count, bytes } = total(list);
    if (measuring && count < list.length) return intl.formatMessage({ id: "apps.size.measuring" });
    if (count === 0 && list.length > 0) return intl.formatMessage({ id: "apps.size.unknown" });
    return formatBytes(intl, bytes);
  };

  return (
    <div className="grid gap-4">
      <div className="grid gap-2.5 sm:grid-cols-3">
        <Fact title={size(all)}>
          <FormattedMessage id="apps.fact.total" values={{ count: measuring ? all.length : total(all).count }} />
        </Fact>
        {knowsUse && (
          <Fact title={size(unused)}>
            <FormattedMessage id="apps.fact.unused" values={{ count: unused.length, months: UNUSED_MONTHS }} />
          </Fact>
        )}
        {startup.data && (
          <Fact title={intl.formatNumber(startup.data.filter((s) => s.enabled).length)}>
            <FormattedMessage id="apps.fact.startup" />
          </Fact>
        )}
      </div>
      <p role="status" className={measuring || sizes.isError ? "text-muted" : "sr-only"}>
        {measuring ? <FormattedMessage id="apps.measuring" /> : sizes.isError && <FormattedMessage id="apps.sizesFailed" />}
      </p>
      {failed && (
        <p role="alert" className="flex items-center justify-between gap-3 rounded-md bg-comb-soft px-3 py-2 text-comb">
          <FormattedMessage id="apps.showFailed" />
          <button type="button" onClick={() => setFailed(false)} className="rounded-sm font-semibold underline">
            <FormattedMessage id="open.dismiss" />
          </button>
        </p>
      )}
      <ActivityCard onOpenSystem={() => openPane("activity")} />
      <div className="grid items-start gap-4 lg:grid-cols-[1.5fr_1fr]">
        <section aria-labelledby="apps-installed" className={`${CARD} grid gap-2 p-3.5`}>
          <div className="flex flex-wrap items-center gap-2">
            <h2 id="apps-installed" className="me-auto font-semibold">
              <FormattedMessage id="apps.installed" />
            </h2>
            {knowsUse && (
              <button
                type="button"
                aria-pressed={unusedOnly}
                onClick={() => setUnusedOnly(!unusedOnly)}
                className={`h-7 rounded-sm border border-border px-2 font-semibold hover:bg-surface-2 ${unusedOnly ? "bg-surface-2" : ""}`}
              >
                <FormattedMessage id="apps.unusedOnly" />
              </button>
            )}
            <select
              aria-label={intl.formatMessage({ id: "browse.sort.by" })}
              value={sort}
              onChange={(e) => setSort(e.target.value as AppSort)}
              className="h-7 rounded-sm border border-border bg-surface px-2"
            >
              {APP_SORTS.filter((s) => knowsUse || s.sort !== "lastUsed").map((s) => (
                <option key={s.sort} value={s.sort}>
                  {intl.formatMessage({ id: s.label })}
                </option>
              ))}
            </select>
            <IconButton
              label={intl.formatMessage({ id: "apps.refresh" })}
              icon={RefreshCw}
              disabled={sizes.isFetching}
              onClick={() => void client.invalidateQueries({ queryKey: ["apps"] })}
              className="disabled:opacity-50"
            />
          </div>
          <AppList apps={shown} filtered={filtered} biggest={Math.max(0, ...shown.map((a) => a.bytes ?? 0))} knowsUse={knowsUse} measuring={measuring} onReveal={(id) => void show(commands.appsReveal(id))} />
          <p className="text-[12.5px] text-muted">
            <FormattedMessage id="apps.uninstallHint" values={{ os }} />
          </p>
          {os === "windows" && (
            <div>
              <button type="button" onClick={() => openPane("installed")} className={BUTTON}>
                <ExternalLink size={16} strokeWidth={1.9} aria-hidden="true" />
                <FormattedMessage id="apps.openInstalled" />
              </button>
            </div>
          )}
        </section>
        <section aria-labelledby="apps-startup" className={`${CARD} grid gap-2 p-3.5`}>
          <h2 id="apps-startup" className="font-semibold">
            <FormattedMessage id="apps.startup" />
          </h2>
          {startup.isError ? (
            <p role="alert" className="text-comb">
              <FormattedMessage id="apps.startupFailed" />
            </p>
          ) : (
            <StartupList items={startup.data ?? []} />
          )}
          <p className="text-[12.5px] text-muted">
            <FormattedMessage id="apps.startupHint" values={{ os }} />
          </p>
          {os !== "linux" && (
            <div>
              <button type="button" onClick={() => openPane("startup")} className={BUTTON}>
                <ExternalLink size={16} strokeWidth={1.9} aria-hidden="true" />
                <FormattedMessage id="apps.openStartup" />
              </button>
            </div>
          )}
        </section>
      </div>
    </div>
  );
}

function Fact({ title, children }: { title: string; children: ReactNode }) {
  return (
    <div className={`${CARD} grid gap-0.5 p-3.5`}>
      <b className="font-display text-xl font-semibold">{title}</b>
      <span className="text-[12.5px] text-muted">{children}</span>
    </div>
  );
}

function AppList({
  apps,
  filtered,
  biggest,
  knowsUse,
  measuring,
  onReveal,
}: {
  apps: AppView[];
  filtered: boolean;
  biggest: number;
  knowsUse: boolean;
  measuring: boolean;
  onReveal: (id: string) => void;
}) {
  const intl = useIntl();
  if (apps.length === 0) {
    return (
      <p className="text-muted">
        <FormattedMessage id={filtered ? "apps.noneUnused" : "apps.none"} />
      </p>
    );
  }
  return (
    <ul className="grid">
      {apps.map((app) => (
        <li key={app.id} className="flex min-h-[44px] items-center gap-2.5 border-t border-border first:border-t-0">
          <AppWindow size={18} strokeWidth={1.9} aria-hidden="true" className="shrink-0 text-muted" />
          <div className="grid min-w-0 flex-1 gap-1 py-1.5">
            <div className="flex items-baseline gap-2">
              <span className="min-w-0 truncate font-semibold" title={app.name}>
                {app.name}
              </span>
              {app.version && <span className="shrink-0 text-[12px] text-muted">{app.version}</span>}
              <span className="ms-auto shrink-0 tabular-nums">
                {app.bytes !== null ? formatBytes(intl, app.bytes) : <FormattedMessage id={measuring && app.measurable ? "apps.size.measuring" : "apps.size.unknown"} />}
              </span>
            </div>
            <div className="flex items-center gap-2">
              <span aria-hidden="true" className="h-1.5 min-w-0 flex-1 overflow-hidden rounded-full bg-surface-3">
                <span className="block h-full rounded-full bg-yolk" style={{ width: `${biggest > 0 ? ((app.bytes ?? 0) / biggest) * 100 : 0}%` }} />
              </span>
              {knowsUse && (
                <span className="w-[150px] shrink-0 text-end text-[12px] text-muted">
                  {app.last_used === null ? (
                    <FormattedMessage id="apps.lastUsed.none" />
                  ) : (
                    <FormattedMessage id="apps.lastUsed" values={{ date: formatDate(intl, app.last_used) }} />
                  )}
                </span>
              )}
            </div>
          </div>
          {app.can_reveal && <IconButton label={intl.formatMessage({ id: "storage.reveal" }, { name: app.name })} icon={FolderSearch} onClick={() => onReveal(app.id)} />}
        </li>
      ))}
    </ul>
  );
}

function StartupList({ items }: { items: StartupView[] }) {
  if (items.length === 0) {
    return (
      <p className="text-muted">
        <FormattedMessage id="apps.startup.none" />
      </p>
    );
  }
  const sorted = [...items].sort((a, b) => Number(b.enabled) - Number(a.enabled) || a.name.localeCompare(b.name));
  return (
    <ul className="grid">
      {sorted.map((item, i) => (
        <li key={`${item.id}:${i}`} className="flex min-h-[34px] items-center gap-2 border-t border-border first:border-t-0">
          <span className="min-w-0 flex-1 truncate" title={item.id}>
            {item.name}
          </span>
          <span className="shrink-0 text-[12px] text-muted">
            <FormattedMessage id={!item.enabled ? "apps.startup.off" : item.everyone ? "apps.startup.everyone" : "apps.startup.you"} />
          </span>
        </li>
      ))}
    </ul>
  );
}
