// SPDX-License-Identifier: GPL-3.0-or-later
import { useQueryClient } from "@tanstack/react-query";
import { useEffect } from "react";
import { FormattedMessage, useIntl } from "react-intl";

import { type CacheView, commands } from "../../bindings";
import { trashName } from "../../i18n/format";
import { currentOs } from "../../shell/platform";
import { useFeedback } from "../feedback/FeedbackProvider";
import { PlanDialog } from "../plans/PlanDialog";
import { usePlanFlow } from "../plans/usePlanFlow";

/** Everything read from the looks at the space. */
export const SPACE_KEY = ["space"] as const;

export const totalBytes = (list: { bytes: number | null }[]) => list.reduce((total, c) => total + (c.bytes ?? 0), 0);

/** The dry run of `plans_caches`, through the plan dialog like every other change. */
export function CleanDialog({ caches, onClose }: { caches: CacheView[] | null; onClose: () => void }) {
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
      bytes={totalBytes(caches ?? [])}
      onApply={(resolution, deletePermanently, insteadOfTrash) => void apply(resolution, deletePermanently, insteadOfTrash)}
      onCancel={() => {
        cancel();
        onClose();
      }}
    />
  );
}
