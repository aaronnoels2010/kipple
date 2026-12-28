// SPDX-License-Identifier: GPL-3.0-or-later
import { useQueryClient } from "@tanstack/react-query";
import { useEffect } from "react";
import { FormattedMessage, useIntl } from "react-intl";

import { commands } from "../../bindings";
import { trashName } from "../../i18n/format";
import { currentOs } from "../../shell/platform";
import { useFeedback } from "../feedback/FeedbackProvider";
import { PlanDialog } from "./PlanDialog";
import { usePlanFlow } from "./usePlanFlow";

/**
 * Manual "Move to Trash" (K-4.10): the dry run of `plans_trash` for the Items in the shared plan
 * dialog (with its no-Trash consent, and "Delete permanently" for who wants the space at once),
 * `plans_apply` with progress, then the toast with Undo.
 * `itemIds: null` = closed.
 */
export function TrashDialog({
  itemIds,
  itemName,
  bytes,
  onClose,
}: {
  itemIds: number[] | null;
  itemName?: (id: number) => string | undefined;
  bytes?: number;
  onClose: () => void;
}) {
  const intl = useIntl();
  const client = useQueryClient();
  const feedback = useFeedback();
  const { phase, start, apply, cancel } = usePlanFlow();
  const trash = trashName(intl, currentOs());

  useEffect(() => {
    if (itemIds) void start(() => commands.plansTrash(itemIds));
  }, [itemIds, start]);

  useEffect(() => {
    if (phase.kind !== "done") return;
    feedback.applied(phase.report, "cleanup");
    cancel();
    onClose();
    void client.invalidateQueries({ queryKey: ["items"] });
    void client.invalidateQueries({ queryKey: ["storage"] });
  }, [phase, feedback, cancel, onClose, client]);

  return (
    <PlanDialog
      phase={itemIds ? phase : { kind: "idle" }}
      title={<FormattedMessage id="trash.dialog.title" values={{ count: itemIds?.length ?? 0, trash }} />}
      applyLabel={(count) => <FormattedMessage id="trash.dialog.go" values={{ count, trash }} />}
      itemName={itemName}
      canDelete
      bytes={bytes}
      onApply={(resolution, deletePermanently, insteadOfTrash) => void apply(resolution, deletePermanently, insteadOfTrash)}
      onCancel={() => {
        cancel();
        onClose();
      }}
    />
  );
}
