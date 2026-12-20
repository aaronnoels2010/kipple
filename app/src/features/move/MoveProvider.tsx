// SPDX-License-Identifier: GPL-3.0-or-later
import { useQueryClient } from "@tanstack/react-query";
import { createContext, type DragEvent, type ReactNode, useCallback, useContext, useEffect, useMemo, useRef, useState } from "react";
import { FormattedMessage } from "react-intl";

import { type Coded, commands, type DestinationRef } from "../../bindings";
import { useFeedback } from "../feedback/FeedbackProvider";
import { PlanDialog } from "../plans/PlanDialog";
import { usePlanFlow } from "../plans/usePlanFlow";
import { draggedItems, setDraggedItems } from "./drag";

/** An Item as a move needs it: its ID, and its name to show. */
export interface MovedItem {
  id: number;
  name: string;
}

/** Where to: what `plans_move` gets, and the folder's name to show. */
export interface MoveTarget {
  destination: DestinationRef;
  name: string;
}

export type MoveNotice =
  | { kind: "cut"; count: number }
  /** Paste with no folder to paste into. */
  | { kind: "needsFolder" }
  | { kind: "failed"; error: Coded };

interface MoveContext {
  /** What Cut holds, until it is pasted or let go. */
  clipboard: MovedItem[];
  cut: (items: MovedItem[]) => void;
  clearCut: () => void;
  /** Moves what Cut holds into `target`: a dry run first. */
  paste: (target: MoveTarget | null) => void;
  /** Moves `items` into `target`: a dry run first. */
  move: (items: MovedItem[], target: MoveTarget) => void;
  /** Asks for a folder in the OS's dialog, then moves `items` there. */
  moveTo: (items: MovedItem[]) => void;
  /** A drag of `items` starts. */
  startDrag: (e: DragEvent, items: MovedItem[]) => void;
  /** Something was dropped on `target`: moves it if it was Items. */
  drop: (e: DragEvent, target: MoveTarget) => void;
  /** A plan is being made, shown or run. */
  busy: boolean;
  notice: MoveNotice | null;
  dismissNotice: () => void;
}

const Context = createContext<MoveContext | undefined>(undefined);

/**
 * Moves within a drive (K-7.1) from Browse and the sidebar: drag & drop, cut and paste, and "Move
 * to…". Each one asks `plans_move` for a plan, shows it in the dry-run dialog and applies it on
 * confirm. The result goes to the toast with Undo (K-4.10); Cut and what fails before a plan show
 * in {@link MoveNoticeBar}.
 */
export function MoveProvider({ children }: { children: ReactNode }) {
  const client = useQueryClient();
  const { applied } = useFeedback();
  const flow = usePlanFlow();
  const { start, apply, cancel, phase } = flow;
  const [clipboard, setClipboard] = useState<MovedItem[]>([]);
  const [notice, setNotice] = useState<MoveNotice | null>(null);
  const [request, setRequest] = useState<{ items: MovedItem[]; target: MoveTarget; fromCut: boolean } | null>(null);
  const dragged = useRef<MovedItem[]>([]);

  const run = useCallback(
    (items: MovedItem[], target: MoveTarget, fromCut = false) => {
      if (items.length === 0) return;
      setNotice(null);
      setRequest({ items, target, fromCut });
      void start(() =>
        commands.plansMove(
          items.map((i) => i.id),
          target.destination,
        ),
      );
    },
    [start],
  );

  const moveTo = useCallback(
    (items: MovedItem[]) => {
      if (items.length === 0) return;
      setNotice(null);
      void (async () => {
        const picked = await commands.destinationsPick().catch(() => null);
        if (picked === null) return setNotice({ kind: "failed", error: { code: "destination_dialog_failed", params: {} } });
        if (picked.status === "error") return setNotice({ kind: "failed", error: picked.error });
        // Cancelled.
        if (picked.data === null) return;
        run(items, { destination: { kind: "token", token: picked.data.token }, name: picked.data.name });
      })();
    },
    [run],
  );

  // The result of a run: the dialog closes and the toast says what happened, with Undo.
  useEffect(() => {
    if (phase.kind !== "done" || !request) return;
    applied(phase.report, "move", request.target.name);
    if (request.fromCut) setClipboard([]);
    setRequest(null);
    cancel();
    void client.invalidateQueries({ queryKey: ["items"] });
  }, [phase, request, cancel, client, applied]);

  const value = useMemo<MoveContext>(
    () => ({
      clipboard,
      cut: (items) => {
        setClipboard(items);
        setNotice(items.length > 0 ? { kind: "cut", count: items.length } : null);
      },
      clearCut: () => {
        setClipboard([]);
        setNotice(null);
      },
      paste: (target) => {
        if (clipboard.length === 0) return;
        if (!target) return setNotice({ kind: "needsFolder" });
        run(clipboard, target, true);
      },
      move: (items, target) => run(items, target),
      moveTo,
      startDrag: (e, items) => {
        dragged.current = items;
        setDraggedItems(e.dataTransfer, items.map((i) => i.id));
      },
      drop: (e, target) => {
        const ids = draggedItems(e.dataTransfer);
        if (ids.length === 0) return;
        e.preventDefault();
        const names = new Map(dragged.current.map((i) => [i.id, i.name]));
        run(
          ids.map((id) => ({ id, name: names.get(id) ?? "" })),
          target,
        );
      },
      busy: phase.kind !== "idle",
      notice,
      dismissNotice: () => setNotice(null),
    }),
    [clipboard, moveTo, notice, phase.kind, run],
  );

  const names = useMemo(() => new Map(request?.items.map((i) => [i.id, i.name])), [request]);
  return (
    <Context.Provider value={value}>
      {children}
      <PlanDialog
        phase={phase}
        title={
          <FormattedMessage id="move.dialog.title" values={{ count: request?.items.length ?? 0, folder: request?.target.name ?? "" }} />
        }
        applyLabel={(count) => <FormattedMessage id="move.dialog.apply" values={{ count }} />}
        itemName={(id) => names.get(id) || undefined}
        onApply={(resolution, deletePermanently) => void apply(resolution, deletePermanently)}
        onCancel={() => {
          setRequest(null);
          cancel();
        }}
      />
    </Context.Provider>
  );
}

/** The move actions, or `undefined` outside a {@link MoveProvider} (then moving is off). */
export function useMove(): MoveContext | undefined {
  return useContext(Context);
}
