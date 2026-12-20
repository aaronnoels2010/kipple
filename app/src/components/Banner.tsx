// SPDX-License-Identifier: GPL-3.0-or-later
import type { LucideIcon } from "lucide-react";
import type { ReactNode } from "react";

export type BannerKind = "info" | "warn" | "danger" | "ok" | "recovery";

const KIND: Record<BannerKind, { box: string; icon: string }> = {
  info: { box: "bg-sky-soft border-sky/30", icon: "text-sky" },
  warn: { box: "bg-amber-soft border-amber/30", icon: "text-amber" },
  danger: { box: "bg-comb-soft border-comb/30", icon: "text-comb" },
  ok: { box: "bg-sage-soft border-sage/30", icon: "text-sage" },
  // DESIGN.md §8: the recovery banner is dashed yolk.
  recovery: { box: "bg-yolk-soft border-dashed border-[1.5px] border-yolk-ink/45", icon: "text-yolk-ink" },
};

/** A message at the top of a screen, with its actions (DESIGN.md §8 "Banner"). `role` is
 * `alert` for something that went wrong, `status` otherwise. */
export function Banner({
  kind,
  icon: Icon,
  title,
  children,
  actions,
  role = kind === "danger" ? "alert" : "status",
}: {
  kind: BannerKind;
  icon: LucideIcon;
  title: ReactNode;
  children?: ReactNode;
  actions?: ReactNode;
  role?: "alert" | "status" | "region";
}) {
  const { box, icon } = KIND[kind];
  return (
    <div role={role} className={`flex items-start gap-3 rounded-md border px-[14px] py-3 ${box}`}>
      <Icon size={18} strokeWidth={1.9} aria-hidden="true" className={`mt-0.5 shrink-0 ${icon}`} />
      <div className="grid min-w-0 flex-1 gap-0.5">
        <b className="font-semibold">{title}</b>
        {children && <div className="text-[13px] text-muted">{children}</div>}
      </div>
      {actions && <div className="flex flex-wrap gap-1.5 self-center">{actions}</div>}
    </div>
  );
}

/** The small buttons in banners, toasts and dialogs. */
export const BUTTON_SM =
  "inline-flex h-[28px] items-center gap-1.5 rounded-md border border-border bg-surface px-2.5 text-[13px] font-semibold shadow-1 hover:bg-surface-2 disabled:opacity-50";
export const BUTTON_SM_PRIMARY =
  "inline-flex h-[28px] items-center gap-1.5 rounded-md bg-yolk px-2.5 text-[13px] font-semibold text-on-yolk shadow-1 hover:bg-yolk-hover disabled:opacity-50";
