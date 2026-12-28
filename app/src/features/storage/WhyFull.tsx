// SPDX-License-Identifier: GPL-3.0-or-later
// "Why is my disk full?" (FUNCTIONAL_PLAN §9a, ADR-0009): what apps keep that they can make
// again, what happens when it goes, and what grew. Only caches Kipple knows can be cleaned up;
// the others are shown, and Kipple says that it doesn't know them.
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { RefreshCw } from "lucide-react";
import { type ReactNode, useCallback, useEffect, useState } from "react";
import { FormattedMessage, useIntl } from "react-intl";

import { type CacheView, commands, type LocationView, type SpaceSinceView } from "../../bindings";
import { IconButton } from "../../components/IconButton";
import { formatBytes, trashName } from "../../i18n/format";
import { currentOs } from "../../shell/platform";
import { formatDate, locationName } from "../browse/format";
import { BackendError } from "../browse/useItems";
import { useFeedback } from "../feedback/FeedbackProvider";
import { PlanDialog } from "../plans/PlanDialog";
import { usePlanFlow } from "../plans/usePlanFlow";

const CARD = "grid gap-2 rounded-lg border border-border bg-surface p-3.5 shadow-1";
const BUTTON =
  "inline-flex h-[34px] shrink-0 items-center rounded-md border border-border bg-surface px-3 font-semibold shadow-1 hover:bg-surface-2 disabled:opacity-50";
/** Measuring reads every cache: not on every visit. */
const FRESH_MS = 10 * 60_000;
const SPACE_KEY = ["space"] as const;

const EFFECTS: Record<string, string> = {
  rebuilt: "space.effect.rebuilt",
  downloaded: "space.effect.downloaded",
};
/** Why Kipple leaves these to their own app, and what to do there. */
const OWN_TOOL: Record<string, string> = {
  docker: "space.own.docker",
  pnpm: "space.own.pnpm",
  uv: "space.own.uv",
  huggingface: "space.own.huggingface",
  playwright: "space.own.playwright",
};

const sum = (list: { bytes: number | null }[]) => list.reduce((total, c) => total + (c.bytes ?? 0), 0);

export function WhyFull({ locations }: { locations: LocationView[] }) {
  const intl = useIntl();
  const [cleaning, setCleaning] = useState<CacheView[] | null>(null);
  const close = useCallback(() => setCleaning(null), []);
  const space = useQuery({
    queryKey: SPACE_KEY,
    queryFn: async () => {
      const result = await commands.spaceOverview();
      if (result.status === "error") throw new BackendError(result.error.code);
      return result.data;
    },
    staleTime: FRESH_MS,
    gcTime: FRESH_MS,
  });

  if (space.isError) {
    return (
      <p role="alert" className="rounded-md bg-comb-soft px-3 py-2 text-comb">
        <FormattedMessage id="space.error" />
        <button type="button" onClick={() => void space.refetch()} className="ms-3 font-semibold underline">
          <FormattedMessage id="locations.retry" />
        </button>
      </p>
    );
  }
  if (!space.data) {
    return (
      <p role="status" className="text-muted">
        <FormattedMessage id="space.loading" />
      </p>
    );
  }

  const removable = space.data.caches.filter((c) => c.effect !== "own_tool");
  const own = space.data.caches.filter((c) => c.effect === "own_tool");
  const ready = removable.filter((c) => !c.in_use);
  return (
    <div className="grid gap-4">
      <section aria-labelledby="space-caches" className={CARD}>
        <div className="flex flex-wrap items-center gap-2">
          <h2 id="space-caches" className="me-auto font-semibold">
            <FormattedMessage id="space.caches" values={{ size: formatBytes(intl, sum(removable)) }} />
          </h2>
          <IconButton label={intl.formatMessage({ id: "space.refresh" })} icon={RefreshCw} disabled={space.isFetching} onClick={() => void space.refetch()} />
          {ready.length > 1 && (
            <button type="button" onClick={() => setCleaning(ready)} className={BUTTON}>
              <FormattedMessage id="space.cleanAll" values={{ size: formatBytes(intl, sum(ready)) }} />
            </button>
          )}
        </div>
        <p className="text-muted">
          <FormattedMessage id={removable.length ? "space.caches.intro" : "space.caches.none"} />
        </p>
        <ul className="grid gap-1">
          {removable.map((cache) => (
            <Row key={cache.id} name={cache.name} bytes={cache.bytes} text={<FormattedMessage id={EFFECTS[cache.effect] ?? "space.effect.rebuilt"} />}>
              {cache.in_use && (
                <span id={`space-use-${cache.id}`} className="text-[12.5px] text-muted">
                  <FormattedMessage id="space.inUse" values={{ app: cache.name }} />
                </span>
              )}
              <button
                type="button"
                disabled={cache.in_use}
                aria-label={intl.formatMessage({ id: "space.clean.label" }, { app: cache.name })}
                aria-describedby={cache.in_use ? `space-use-${cache.id}` : undefined}
                onClick={() => setCleaning([cache])}
                className={BUTTON}
              >
                <FormattedMessage id="space.clean" />
              </button>
            </Row>
          ))}
        </ul>
      </section>
      <div className="grid items-start gap-4 lg:grid-cols-2">
        <Changes since={space.data.since} locations={locations} />
        {own.length > 0 && (
          <section aria-labelledby="space-own" className={CARD}>
            <h2 id="space-own" className="font-semibold">
              <FormattedMessage id="space.own" />
            </h2>
            <ul className="grid gap-1">
              {own.map((cache) => (
                <Row key={cache.id} name={cache.name} bytes={cache.bytes} text={<FormattedMessage id={OWN_TOOL[cache.id] ?? "space.own.other"} />} />
              ))}
            </ul>
          </section>
        )}
        {space.data.other.length > 0 && (
          <section aria-labelledby="space-other" className={CARD}>
            <h2 id="space-other" className="font-semibold">
              <FormattedMessage id="space.other" />
            </h2>
            <p className="text-muted">
              <FormattedMessage id="space.other.intro" />
            </p>
            <ul className="grid gap-1">
              {space.data.other.map((folder) => (
                <Row key={folder.name} name={folder.name} bytes={folder.bytes ?? 0} />
              ))}
            </ul>
            {(space.data.other_rest ?? 0) > 0 && (
              <p className="text-[12.5px] text-muted">
                <FormattedMessage id="space.other.rest" values={{ size: formatBytes(intl, space.data.other_rest ?? 0) }} />
              </p>
            )}
          </section>
        )}
      </div>
      <CleanDialog caches={cleaning} onClose={close} />
    </div>
  );
}

function Row({ name, bytes, text, children }: { name: string; bytes: number | null; text?: ReactNode; children?: ReactNode }) {
  const intl = useIntl();
  return (
    <li className="flex min-h-9 flex-wrap items-center gap-x-3 gap-y-1">
      <span className="grid min-w-40 flex-1">
        <span className="truncate" title={name}>
          {name}
        </span>
        {text && <span className="text-[12.5px] text-muted">{text}</span>}
      </span>
      <span className="tabular-nums">{bytes === null ? <FormattedMessage id="apps.size.unknown" /> : formatBytes(intl, bytes)}</span>
      {children}
    </li>
  );
}

function Changes({ since, locations }: { since: SpaceSinceView | null; locations: LocationView[] }) {
  const intl = useIntl();
  // A Location that was removed since has no name any more.
  const rows = (since?.changes ?? []).flatMap((change) => {
    const location = locations.find((l) => l.id === change.location_id);
    const name = change.location_id === null ? change.name : location && locationName(location);
    return name ? [{ name, bytes: change.bytes ?? 0 }] : [];
  });
  const used = since?.used ?? null;
  return (
    <section aria-labelledby="space-changes" className={CARD}>
      <h2 id="space-changes" className="font-semibold">
        {since ? <FormattedMessage id="space.changes" values={{ date: formatDate(intl, since.since ?? 0) }} /> : <FormattedMessage id="space.changes.title" />}
      </h2>
      <p className="text-muted">
        {!since ? (
          <FormattedMessage id="space.changes.first" />
        ) : used !== null && (
          <FormattedMessage id={used >= 0 ? "space.changes.less" : "space.changes.more"} values={{ size: formatBytes(intl, Math.abs(used)) }} />
        )}
      </p>
      {since && rows.length === 0 && (
        <p className="text-muted">
          <FormattedMessage id="space.changes.none" />
        </p>
      )}
      <ul className="grid gap-1">
        {rows.map(({ name, bytes }, n) => (
          <li key={n} className="flex min-h-7 items-center gap-3">
            <span className="min-w-0 flex-1 truncate" title={name}>
              {name}
            </span>
            <span className="tabular-nums">
              <FormattedMessage id={bytes > 0 ? "space.changes.grew" : "space.changes.shrank"} values={{ size: formatBytes(intl, Math.abs(bytes)) }} />
            </span>
          </li>
        ))}
      </ul>
    </section>
  );
}

/** The dry run of `plans_caches`, through the plan dialog like every other change. */
function CleanDialog({ caches, onClose }: { caches: CacheView[] | null; onClose: () => void }) {
  const intl = useIntl();
  const client = useQueryClient();
  const feedback = useFeedback();
  const { phase, start, apply, cancel } = usePlanFlow();
  const trash = trashName(intl, currentOs());
  const apps = intl.formatList(caches?.map((c) => c.name) ?? []);

  useEffect(() => {
    if (caches) void start(() => commands.plansCaches(caches.map((c) => c.id)));
  }, [caches, start]);

  useEffect(() => {
    if (phase.kind !== "done") return;
    feedback.applied(phase.report, "cleanup");
    cancel();
    onClose();
    void client.invalidateQueries({ queryKey: SPACE_KEY });
    void client.invalidateQueries({ queryKey: ["storage"] });
  }, [phase, feedback, cancel, onClose, client]);

  return (
    <PlanDialog
      phase={caches ? phase : { kind: "idle" }}
      title={<FormattedMessage id="space.dialog.title" values={{ apps }} />}
      applyLabel={() => <FormattedMessage id="space.dialog.go" values={{ trash }} />}
      details={() => (
        <p className="text-muted">
          <FormattedMessage id="space.dialog.note" values={{ trash }} />
        </p>
      )}
      canDelete
      bytes={sum(caches ?? [])}
      onApply={(resolution, deletePermanently, insteadOfTrash) => void apply(resolution, deletePermanently, insteadOfTrash)}
      onCancel={() => {
        cancel();
        onClose();
      }}
    />
  );
}
