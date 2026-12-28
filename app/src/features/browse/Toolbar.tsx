// SPDX-License-Identifier: GPL-3.0-or-later
import { ArrowDownAZ, ArrowUpAZ, LayoutGrid, List, PanelRight } from "lucide-react";
import type { ReactNode } from "react";
import { useIntl } from "react-intl";

import type { SortField } from "../../bindings";
import { IconButton } from "../../components/IconButton";
import { useBrowseState } from "./BrowseProvider";
import {
  CATEGORIES,
  DATE_PRESETS,
  type DatePreset,
  SIZE_PRESETS,
  type SizePreset,
  SORT_FIELDS,
  type StatusPreset,
} from "./model";

const DATE_LABELS = {
  any: "browse.date.any",
  week: "browse.date.week",
  month: "browse.date.month",
  year: "browse.date.year",
  older: "browse.date.older",
} as const;
const SIZE_LABELS = {
  any: "browse.size.any",
  small: "browse.size.small",
  medium: "browse.size.medium",
  large: "browse.size.large",
} as const;
const STATUS_OPTIONS = [
  { value: "any", label: "browse.status.any" },
  { value: "hidden", label: "browse.status.hidden" },
  { value: "placeholder", label: "browse.status.placeholder" },
  { value: "offline", label: "browse.status.offline" },
] as const satisfies readonly { value: StatusPreset; label: string }[];

const SELECT =
  "h-[30px] rounded-md border border-border bg-surface ps-2 pe-1 text-text hover:border-border-strong";

function Select({ label, value, onChange, children }: { label: string; value: string; onChange: (value: string) => void; children: ReactNode }) {
  return (
    <select aria-label={label} value={value} onChange={(e) => onChange(e.target.value)} className={SELECT}>
      {children}
    </select>
  );
}

/** Filters (type, size, date, status), sort and the view switch. */
export function Toolbar() {
  const intl = useIntl();
  const { state, update } = useBrowseState();
  const t = (id: string) => intl.formatMessage({ id });
  const descending = state.sort.descending;
  return (
    <div role="toolbar" aria-label={t("browse.toolbar")} className="flex flex-wrap items-center gap-2">
      <Select label={t("browse.filter.type")} value={state.category} onChange={(category) => update({ category })}>
        <option value="any">{t("browse.category.any")}</option>
        {CATEGORIES.map((c) => (
          <option key={c.code} value={c.code}>
            {t(c.label)}
          </option>
        ))}
      </Select>
      <Select label={t("browse.filter.size")} value={state.size} onChange={(size) => update({ size: size as SizePreset })}>
        {SIZE_PRESETS.map((p) => (
          <option key={p} value={p}>
            {t(SIZE_LABELS[p])}
          </option>
        ))}
      </Select>
      <Select label={t("browse.filter.date")} value={state.date} onChange={(date) => update({ date: date as DatePreset })}>
        {DATE_PRESETS.map((p) => (
          <option key={p} value={p}>
            {t(DATE_LABELS[p])}
          </option>
        ))}
      </Select>
      <Select label={t("browse.filter.status")} value={state.status} onChange={(status) => update({ status: status as StatusPreset })}>
        {STATUS_OPTIONS.map((o) => (
          <option key={o.value} value={o.value}>
            {t(o.label)}
          </option>
        ))}
      </Select>
      <span className="ms-auto flex items-center gap-1.5">
        <Select
          label={t("browse.sort.by")}
          value={state.sort.field}
          onChange={(field) => update({ sort: { ...state.sort, field: field as SortField } })}
        >
          {SORT_FIELDS.map((s) => (
            <option key={s.field} value={s.field}>
              {t(s.label)}
            </option>
          ))}
        </Select>
        <IconButton
          label={t("browse.sort.direction")}
          icon={descending ? ArrowUpAZ : ArrowDownAZ}
          aria-pressed={descending}
          onClick={() => update({ sort: { ...state.sort, descending: !descending } })}
          className="border border-border"
        />
        <button
          type="button"
          aria-pressed={state.preview}
          aria-keyshortcuts="Space"
          onClick={() => update({ preview: !state.preview })}
          className={`inline-flex h-7 items-center gap-1.5 rounded-sm border border-border px-2 font-semibold hover:bg-surface-2 ${state.preview ? "bg-surface-2" : ""}`}
        >
          <PanelRight size={16} strokeWidth={1.9} aria-hidden="true" />
          {t("browse.preview")}
        </button>
        <span role="group" aria-label={t("browse.view")} className="flex gap-1">
          <IconButton
            label={t("browse.view.list")}
            icon={List}
            aria-pressed={state.view === "list"}
            onClick={() => update({ view: "list" })}
            className={state.view === "list" ? "bg-surface-2" : ""}
          />
          <IconButton
            label={t("browse.view.grid")}
            icon={LayoutGrid}
            aria-pressed={state.view === "grid"}
            onClick={() => update({ view: "grid" })}
            className={state.view === "grid" ? "bg-surface-2" : ""}
          />
        </span>
      </span>
    </div>
  );
}
