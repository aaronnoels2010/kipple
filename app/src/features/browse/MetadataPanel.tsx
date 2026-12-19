// SPDX-License-Identifier: GPL-3.0-or-later
import { type ReactNode } from "react";
import { FormattedMessage, type IntlShape, useIntl } from "react-intl";

import type { ItemDetailView } from "../../bindings";
import { formatBytes } from "../../i18n/format";

const dateTime = (intl: IntlShape, ms: number | null) =>
  ms === null ? null : intl.formatDate(ms, { dateStyle: "medium", timeStyle: "short" });

const SOURCES: Record<string, string> = {
  spotlight: "meta.source.spotlight",
  recent_items: "meta.source.recentItems",
  xbel: "meta.source.xbel",
  kde_recent: "meta.source.kdeRecent",
  kipple: "meta.source.kipple",
};

/** `93` is "1:33", `3725` is "1:02:05". */
export function formatDuration(seconds: number): string {
  const s = Math.max(0, Math.round(seconds));
  const [h, m, rest] = [Math.floor(s / 3600), Math.floor((s % 3600) / 60), s % 60];
  const two = (n: number) => String(n).padStart(2, "0");
  return h > 0 ? `${h}:${two(m)}:${two(rest)}` : `${m}:${two(rest)}`;
}

/** Where a last-used time came from; a source this version doesn't know is shown as its code. */
function SourceName({ code }: { code: string }) {
  const id = SOURCES[code];
  return id ? <FormattedMessage id={id} /> : <>{code}</>;
}

function Row({ label, children }: { label: string; children: ReactNode }) {
  return (
    <div className="grid grid-cols-[7rem_1fr] gap-2 py-1">
      <dt className="text-muted">
        <FormattedMessage id={label} />
      </dt>
      <dd className="min-w-0 break-words">{children}</dd>
    </div>
  );
}

/** What the index knows about one Item (K-3.4). Rows with nothing to say are left out. */
export function MetadataPanel({ detail }: { detail: ItemDetailView }) {
  const intl = useIntl();
  const { item } = detail;
  const camera = [detail.camera_make, detail.camera_model].filter(Boolean).join(" ");
  const rows: [string, ReactNode][] = [];
  if (item.kind !== "dir") rows.push(["meta.size", formatBytes(intl, item.size ?? 0)]);
  rows.push(["meta.modified", dateTime(intl, item.modified)]);
  rows.push(["meta.created", dateTime(intl, item.created)]);
  rows.push(["meta.location", <span title={item.path}>{item.path}</span>]);
  // Text, never a link: a click in the webview must not navigate, and the URL is whatever the
  // website said. The backend has already kept only http and https ones.
  rows.push(["meta.origin", detail.origin_url]);
  rows.push([
    "meta.lastUsed",
    item.last_used === null ? (
      <FormattedMessage id="meta.lastUsed.never" />
    ) : (
      <>
        {dateTime(intl, item.last_used)}
        {detail.last_used_source && (
          <span className="text-muted">
            {" "}
            (<SourceName code={detail.last_used_source} />)
          </span>
        )}
      </>
    ),
  ]);
  if (detail.width !== null && detail.height !== null) rows.push(["meta.dimensions", `${detail.width} × ${detail.height}`]);
  rows.push(["meta.takenAt", dateTime(intl, detail.taken_at)]);
  rows.push(["meta.camera", camera || null]);
  if (detail.duration_seconds !== null) rows.push(["meta.duration", formatDuration(detail.duration_seconds)]);
  if (detail.pages !== null) rows.push(["meta.pages", intl.formatNumber(detail.pages)]);
  return (
    <section aria-label={intl.formatMessage({ id: "meta.label" })} className="text-sm">
      <h3 className="mb-1 truncate font-semibold" title={item.name}>
        {item.name}
      </h3>
      {item.is_placeholder && (
        <p className="mb-1 text-muted">
          <FormattedMessage id="meta.placeholder" />
        </p>
      )}
      {item.offline && (
        <p className="mb-1 text-muted">
          <FormattedMessage id="meta.offline" />
        </p>
      )}
      <dl>
        {rows.map(([label, value]) => value !== null && value !== undefined && <Row key={label} label={label}>{value}</Row>)}
      </dl>
    </section>
  );
}
