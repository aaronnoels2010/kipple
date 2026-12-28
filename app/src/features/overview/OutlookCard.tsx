// SPDX-License-Identifier: GPL-3.0-or-later
// "Your disk never gets full again" (FUNCTIONAL_PLAN §9a): when the disk is full at this pace,
// what grew most, and the safe clean-up ready to review. Nothing goes by itself.
import { useQuery } from "@tanstack/react-query";
import { HardDrive } from "lucide-react";
import { useCallback, useState } from "react";
import { FormattedMessage, useIntl } from "react-intl";

import { type CacheView, commands, type OutlookView } from "../../bindings";
import { errorKey, Notice } from "../../components/Notice";
import { formatBytes } from "../../i18n/format";
import { formatDate, locationName } from "../browse/format";
import { BackendError } from "../browse/useItems";
import { useLocations } from "../browse/useLocations";
import { SETTINGS_ERRORS, useSettings } from "../../screens/PreferencesCard";
import { currentOs } from "../../shell/platform";
import { CleanDialog, SPACE_KEY, totalBytes } from "../storage/CleanDialog";

const PRIMARY =
  "inline-flex h-[34px] shrink-0 items-center rounded-md bg-yolk px-3.5 font-semibold text-on-yolk shadow-1 hover:bg-yolk-hover";
const REFRESH_MS = 5 * 60_000;
/** Less free than this is "almost full", whatever the pace. */
const ALMOST_FULL = 0.05;
/** From here on the date is a warning. */
const SOON_DAYS = 45;
/** Less than this isn't worth a button. */
const WORTH_BYTES = 500_000_000;

/** The time left, in the unit people would say it in. */
function away(days: number) {
  if (days < 14) return { unit: "days", count: Math.max(1, days) };
  return days < 60 ? { unit: "weeks", count: Math.round(days / 7) } : { unit: "months", count: Math.round(days / 30) };
}

export function OutlookCard() {
  const intl = useIntl();
  const [cleaning, setCleaning] = useState<CacheView[] | null>(null);
  const close = useCallback(() => setCleaning(null), []);
  const { settings, error, change } = useSettings();
  const { data: locations } = useLocations();
  const { data } = useQuery({
    queryKey: [...SPACE_KEY, "outlook"],
    queryFn: async (): Promise<OutlookView> => {
      const result = await commands.spaceOutlook();
      if (result.status === "error") throw new BackendError(result.error.code);
      return result.data;
    },
    refetchInterval: REFRESH_MS,
    staleTime: 60_000,
    refetchOnWindowFocus: true,
  });
  // An extra: without it, Overview is as it was.
  if (!data) return null;
  const { forecast, grew, ready } = data;
  const total = data.total ?? 0;
  const free = data.free ?? 0;
  const almost = total > 0 && free / total < ALMOST_FULL;
  const days = forecast.kind === "full" ? (forecast.days ?? 0) : null;
  const urgent = almost || (days !== null && days <= SOON_DAYS);
  const location = grew && locations?.find((l) => l.id === grew.location_id);
  const grewName = location ? locationName(location) : grew?.name;
  const size = totalBytes(ready);

  return (
    <section
      aria-labelledby="outlook-title"
      className={`flex flex-wrap items-center gap-x-4 gap-y-3 rounded-lg border p-4 shadow-1 ${urgent ? "border-comb bg-comb-soft" : "border-border bg-surface"}`}
    >
      <HardDrive size={22} strokeWidth={1.9} aria-hidden="true" className={`shrink-0 ${urgent ? "text-comb" : "text-muted"}`} />
      <div className="grid min-w-60 flex-1 gap-0.5">
        <h2 id="outlook-title" className="font-semibold">
          {almost ? (
            <FormattedMessage id="outlook.almost" values={{ free: formatBytes(intl, free) }} />
          ) : days !== null ? (
            <FormattedMessage id="outlook.full" values={away(days)} />
          ) : (
            <FormattedMessage id="outlook.free" values={{ free: formatBytes(intl, free), total: formatBytes(intl, total) }} />
          )}
        </h2>
        <p className={`text-[13px] ${urgent ? "" : "text-muted"}`}>
          {forecast.kind === "learning" ? (
            <FormattedMessage id="outlook.learning" values={{ days: forecast.days ?? 1 }} />
          ) : forecast.kind === "steady" ? (
            <FormattedMessage id="outlook.steady" />
          ) : (
            <FormattedMessage id="outlook.pace" values={{ free: formatBytes(intl, free), total: formatBytes(intl, total) }} />
          )}
          {grew && grewName && (
            <>
              {" "}
              <FormattedMessage id="outlook.grew" values={{ name: grewName, size: formatBytes(intl, grew.bytes ?? 0), date: formatDate(intl, data.since) }} />
            </>
          )}
        </p>
        {settings && !(settings.keep_clean && settings.keep_in_tray) && (
          <p className="text-[12.5px] text-muted">
            <button
              type="button"
              onClick={() => void change({ keep_clean: true, keep_in_tray: true })}
              className="rounded-sm font-semibold text-yolk-ink underline-offset-2 hover:underline"
            >
              <FormattedMessage id="watch.offer" />
            </button>{" "}
            <FormattedMessage id="watch.offerNote" values={{ bar: intl.formatMessage({ id: "settings.trayBar" }, { os: currentOs() }) }} />
          </p>
        )}
        {error && (
          <Notice kind="error">
            <FormattedMessage id={errorKey(SETTINGS_ERRORS, error.code, "settings.error.unknown")} />
          </Notice>
        )}
      </div>
      {size >= WORTH_BYTES && (
        <button type="button" onClick={() => setCleaning(ready)} className={PRIMARY}>
          <FormattedMessage id="outlook.clean" values={{ size: formatBytes(intl, size) }} />
        </button>
      )}
      <CleanDialog caches={cleaning} onClose={close} />
    </section>
  );
}
