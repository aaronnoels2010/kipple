// SPDX-License-Identifier: GPL-3.0-or-later
// "Clean up containers" (FUNCTIONAL_PLAN §9a, ADR-0010): what Docker, Colima and the like keep,
// and the part that is safe to remove. It has no Trash, so the user confirms exactly what goes.
import * as Dialog from "@radix-ui/react-dialog";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { RefreshCw } from "lucide-react";
import { type ReactNode, useId, useState } from "react";
import { FormattedMessage, useIntl } from "react-intl";

import { commands, type ContainersPick, type EngineView } from "../../bindings";
import { BUTTON_SM } from "../../components/Banner";
import { IconButton } from "../../components/IconButton";
import { Modal } from "../../components/Modal";
import { formatBytes, trashName } from "../../i18n/format";
import { currentOs } from "../../shell/platform";
import { BackendError } from "../browse/useItems";
import { SPACE_KEY, totalBytes } from "./CleanDialog";

const KEY = [...SPACE_KEY, "containers"];
const CARD = "grid gap-2 rounded-lg border border-border bg-surface p-3.5 shadow-1";
/** Asking the engines takes seconds: not on every visit. */
const FRESH_MS = 10 * 60_000;

export function ContainersCard() {
  const intl = useIntl();
  const { data, isFetching, refetch } = useQuery({
    queryKey: KEY,
    queryFn: async () => {
      const result = await commands.containersLook();
      if (result.status === "error") throw new BackendError(result.error.code);
      return result.data;
    },
    staleTime: FRESH_MS,
  });
  // An extra: most people have no containers, and then there is nothing to say.
  if (!data || (data.engines.length === 0 && data.stopped.length === 0)) return null;
  const again = <IconButton label={intl.formatMessage({ id: "containers.again" })} icon={RefreshCw} disabled={isFetching} onClick={() => void refetch()} />;
  return (
    <>
      {data.engines.map((engine) => (
        <EngineCard key={engine.id} engine={engine} again={again} looking={isFetching} />
      ))}
      {data.stopped.length > 0 && (
        <p className="flex items-center gap-2 text-[12.5px] text-muted">
          <FormattedMessage id="containers.stopped" values={{ names: intl.formatList(data.stopped) }} />
          {data.engines.length === 0 && again}
        </p>
      )}
    </>
  );
}

type Group = "buildCache" | "images" | "caches" | "build";

function EngineCard({ engine, again, looking }: { engine: EngineView; again: ReactNode; looking: boolean }) {
  const intl = useIntl();
  const client = useQueryClient();
  const titleId = useId();
  // Build output is only known by its name: the user picks it.
  const [off, setOff] = useState<ReadonlySet<Group>>(new Set(["build"]));
  /** What the open dialog asks about: it doesn't change under the user's hands. */
  const [asked, setAsked] = useState<{ pick: ContainersPick; size: string; images: number } | null>(null);
  const clean = useMutation({
    mutationFn: async (pick: ContainersPick) => {
      const result = await commands.containersClean(pick);
      if (result.status === "error") throw new BackendError(result.error.code);
      return result.data;
    },
    onSettled: () => {
      setAsked(null);
      void client.invalidateQueries({ queryKey: KEY });
      void client.invalidateQueries({ queryKey: [...SPACE_KEY, "disk"] });
    },
  });
  const size = (bytes: number | null) => formatBytes(intl, bytes ?? 0);
  const names = (list: { name: string }[]) => intl.formatList(list.map((v) => v.name));
  const { unnamed_images: images, cache_volumes: caches, build_volumes: build, other_volumes: volumes, unused_images: named } = engine;
  const groups = [
    { id: "buildCache" as const, count: 1, bytes: engine.build_cache ?? 0, names: "" },
    { id: "caches" as const, count: caches.length, bytes: totalBytes(caches), names: names(caches) },
    { id: "images" as const, count: images.count, bytes: images.bytes ?? 0, names: "" },
    { id: "build" as const, count: build.length, bytes: totalBytes(build), names: names(build) },
  ].filter((g) => g.count > 0 && g.bytes > 0);
  const picked = groups.filter((g) => !off.has(g.id));
  const has = (id: Group) => picked.some((g) => g.id === id);
  const total = size(totalBytes(picked));
  const ask = () => {
    clean.reset();
    setAsked({
      size: total,
      images: images.count,
      pick: {
        engine: engine.id,
        build_cache: has("buildCache"),
        unnamed_images: has("images"),
        volumes: [...(has("caches") ? caches : []), ...(has("build") ? build : [])].map((v) => v.name),
      },
    });
  };
  const toggle = (id: Group) => {
    const next = new Set(off);
    if (!next.delete(id)) next.add(id);
    setOff(next);
  };

  return (
    <section aria-labelledby={titleId} className={CARD}>
      <div className="flex flex-wrap items-center gap-2">
        <h2 id={titleId} className="me-auto font-semibold">
          <FormattedMessage id="containers.title" values={{ name: engine.name }} />
        </h2>
        {again}
        {groups.length > 0 && (
          <button type="button" disabled={picked.length === 0 || clean.isPending || looking} onClick={ask} className={BUTTON_SM}>
            <FormattedMessage id="containers.clean" values={{ size: total }} />
          </button>
        )}
      </div>
      <p className="text-muted">
        <FormattedMessage id={groups.length > 0 ? "containers.intro" : "containers.nothing"} values={{ trash: trashName(intl, currentOs()) }} />
      </p>
      <p role="status" className={looking ? "text-muted" : "sr-only"}>
        {looking && <FormattedMessage id="containers.looking" />}
      </p>
      {clean.data && (
        <p role="status" className="rounded-md bg-surface-2 px-3 py-2">
          <FormattedMessage id={clean.data.incomplete ? "containers.incomplete" : "containers.done"} values={{ size: size(clean.data.bytes), name: engine.name }} />
        </p>
      )}
      {clean.isError && (
        <p role="alert" className="rounded-md bg-comb-soft px-3 py-2 text-comb">
          <FormattedMessage id="containers.failed" values={{ name: engine.name }} />
        </p>
      )}
      <ul className="grid gap-1.5">
        {groups.map((group) => {
          const label = intl.formatMessage({ id: LABEL[group.id] }, { count: group.count });
          return (
            <li key={group.id} className="flex items-start gap-3">
              <input type="checkbox" aria-label={label} checked={!off.has(group.id)} onChange={() => toggle(group.id)} className="mt-1 size-4 accent-yolk" />
              <span className="grid min-w-0 flex-1">
                <span className="font-medium">{label}</span>
                <span className="break-words text-[12.5px] text-muted">
                  <FormattedMessage id={WHAT[group.id]} values={{ names: group.names }} />
                </span>
              </span>
              <span className="tabular-nums">{size(group.bytes)}</span>
            </li>
          );
        })}
      </ul>
      {(volumes.count > 0 || named.count > 0) && (
        <p className="text-[12.5px] text-muted">
          <FormattedMessage id="containers.kept" values={{ volumes: volumes.count, volumeSize: size(volumes.bytes), images: named.count, imageSize: size(named.bytes) }} />
        </p>
      )}
      <Modal open={asked !== null} onOpenChange={(open) => !open && !clean.isPending && setAsked(null)} width={460}>
        <Dialog.Title className="font-display text-[19px] font-semibold">
          <FormattedMessage id="containers.confirm.title" values={{ size: asked?.size, name: engine.name }} />
        </Dialog.Title>
        <Dialog.Description className="mt-2 text-muted">
          <FormattedMessage id="containers.confirm.text" />
        </Dialog.Description>
        <ul className="mt-3 list-disc ps-5">
          {asked?.pick.build_cache && (
            <li>
              <FormattedMessage id="containers.buildCache" />
            </li>
          )}
          {asked?.pick.unnamed_images && (
            <li>
              <FormattedMessage id="containers.images" values={{ count: asked.images }} />
            </li>
          )}
          {asked?.pick.volumes.map((name) => (
            <li key={name} className="break-all">
              {name}
            </li>
          ))}
        </ul>
        <p role="status" className="mt-3 text-muted">
          {clean.isPending && <FormattedMessage id="containers.cleaning" />}
        </p>
        <div className="mt-5 flex justify-end gap-2">
          <button type="button" disabled={clean.isPending} onClick={() => setAsked(null)} className={BUTTON_SM}>
            <FormattedMessage id="containers.confirm.cancel" />
          </button>
          <button type="button" disabled={clean.isPending} onClick={() => asked && clean.mutate(asked.pick)} className={`${BUTTON_SM} text-comb`}>
            <FormattedMessage id="containers.confirm.go" />
          </button>
        </div>
      </Modal>
    </section>
  );
}

const LABEL: Record<Group, string> = {
  buildCache: "containers.buildCache",
  caches: "containers.caches",
  images: "containers.images",
  build: "containers.build",
};
const WHAT: Record<Group, string> = {
  buildCache: "containers.buildCache.what",
  caches: "containers.caches.what",
  images: "containers.images.what",
  build: "containers.build.what",
};
