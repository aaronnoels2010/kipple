// SPDX-License-Identifier: GPL-3.0-or-later
import { ExternalLink } from "lucide-react";
import { useState } from "react";
import { FormattedMessage, useIntl } from "react-intl";

import { BUTTON_SM } from "../../components/Banner";
import { formatBytes } from "../../i18n/format";
import { currentOs } from "../../shell/platform";
import type { AppUseView } from "../../bindings";
import { CloseDialog } from "./CloseDialog";
import { type ActivitySort, sortActivity } from "./model";
import { useActivity } from "./useApps";

/** Which apps make the computer slow now: memory and processor per app, a new look every few
 * seconds while the screen is open, and a way to close one. */
export function ActivityCard({ onOpenSystem }: { onOpenSystem: () => void }) {
  const intl = useIntl();
  const activity = useActivity();
  const [sort, setSort] = useState<ActivitySort>("memory");
  const [closing, setClosing] = useState<AppUseView | null>(null);
  const [closed, setClosed] = useState<string | null>(null);
  const percent = (n: number) => intl.formatNumber(n / 100, { style: "percent", maximumFractionDigits: 0 });
  const now = activity.data;
  const total = now?.memory_total ?? 0;
  const used = total > 0 ? (now?.memory_used ?? 0) / total : 0;
  return (
    <section aria-labelledby="apps-activity" className="grid gap-2 rounded-lg border border-border bg-surface p-3.5 shadow-1">
      <div className="flex flex-wrap items-center gap-2">
        <h2 id="apps-activity" className="me-auto font-semibold">
          <FormattedMessage id="apps.activity" />
        </h2>
        {(["memory", "cpu"] as const).map((by) => (
          <button
            key={by}
            type="button"
            aria-pressed={sort === by}
            onClick={() => setSort(by)}
            className={`h-7 rounded-sm border border-border px-2 font-semibold hover:bg-surface-2 ${sort === by ? "bg-surface-2" : ""}`}
          >
            <FormattedMessage id={`apps.activity.${by}`} />
          </button>
        ))}
        {currentOs() !== "linux" && (
          <button type="button" onClick={onOpenSystem} className={BUTTON_SM}>
            <ExternalLink size={14} aria-hidden="true" />
            <FormattedMessage id="apps.activity.open" values={{ os: currentOs() }} />
          </button>
        )}
      </div>
      {activity.isError ? (
        <p role="alert" className="text-comb">
          <FormattedMessage id="apps.activity.error" />
        </p>
      ) : !now ? (
        <p role="status" className="text-muted">
          <FormattedMessage id="apps.activity.loading" />
        </p>
      ) : (
        <>
          <p className="text-muted">
            <FormattedMessage
              id="apps.activity.now"
              values={{ used: formatBytes(intl, now.memory_used ?? 0), total: formatBytes(intl, total), cpu: percent(now.cpu ?? 0) }}
            />
          </p>
          {used >= 0.9 && (
            <p className="rounded-md bg-comb-soft px-3 py-2 text-comb">
              <FormattedMessage id="apps.activity.full" />
            </p>
          )}
          <table className="w-full table-fixed text-start">
            <thead className="text-[12.5px] text-muted">
              <tr>
                <th scope="col" className="text-start font-normal">
                  <FormattedMessage id="apps.activity.app" />
                </th>
                <th scope="col" className="w-24 text-end font-normal">
                  <FormattedMessage id="apps.activity.memory" />
                </th>
                <th scope="col" className="w-24 text-end font-normal">
                  <FormattedMessage id="apps.activity.cpu" />
                </th>
                <th scope="col" className="w-24">
                  <span className="sr-only">
                    <FormattedMessage id="apps.close.go" />
                  </span>
                </th>
              </tr>
            </thead>
            <tbody>
              {sortActivity(now.apps, sort).map((app) => (
                <tr key={app.name} className="border-t border-border">
                  <td className="truncate py-1.5" title={app.name}>
                    {app.name}
                  </td>
                  <td className="text-end tabular-nums">{formatBytes(intl, app.memory ?? 0)}</td>
                  <td className="text-end tabular-nums">{percent(app.cpu ?? 0)}</td>
                  <td className="py-1 text-end">
                    {app.closable && (
                      <button
                        type="button"
                        aria-label={intl.formatMessage({ id: "apps.close.label" }, { app: app.name })}
                        onClick={() => {
                          setClosed(null);
                          setClosing(app);
                        }}
                        className={BUTTON_SM}
                      >
                        <FormattedMessage id="apps.close.go" />
                      </button>
                    )}
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
          {closed !== null && (
            <p role="status">
              <FormattedMessage id="apps.close.done" values={{ app: closed }} />
            </p>
          )}
          <p className="text-[12.5px] text-muted">
            <FormattedMessage id="apps.activity.hint" />
          </p>
        </>
      )}
      {closing && (
        <CloseDialog
          app={closing}
          onDone={(done) => {
            if (done) setClosed(closing.name);
            setClosing(null);
            void activity.refetch();
          }}
        />
      )}
    </section>
  );
}
