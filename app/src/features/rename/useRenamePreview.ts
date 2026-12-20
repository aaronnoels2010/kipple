// SPDX-License-Identifier: GPL-3.0-or-later
import { keepPreviousData, useQuery } from "@tanstack/react-query";
import { useEffect, useState } from "react";

import { commands, type RenamePreview, type StepView } from "../../bindings";
import { BackendError } from "../browse/useItems";
import { utcOffsetMinutes } from "./model";

/** ARCHITECTURE §7.4: the preview follows typing after about 50 ms. */
const DEBOUNCE_MS = 50;

function useDebounced<T>(value: T): T {
  const [settled, setSettled] = useState(value);
  useEffect(() => {
    const timer = setTimeout(() => setSettled(value), DEBOUNCE_MS);
    return () => clearTimeout(timer);
  }, [value]);
  return settled;
}

/** The before → after rows for `steps` over `itemIds`, from the Rust engine (the only
 * implementation). Keeps the last answer on screen while the next one loads; `current` says the
 * answer is for these very steps and nothing has been applied since, so it may be acted on. */
export function useRenamePreview(itemIds: number[], steps: StepView[]) {
  const settled = useDebounced(steps);
  const query = useQuery({
    queryKey: ["rename-preview", itemIds, settled],
    queryFn: async (): Promise<RenamePreview> => {
      const result = await commands.renamePreview(itemIds, settled, utcOffsetMinutes());
      if (result.status === "error") throw new BackendError(result.error.code);
      return result.data;
    },
    placeholderData: keepPreviousData,
    enabled: itemIds.length > 0,
  });
  const current = settled === steps && query.isSuccess && !query.isPlaceholderData && !query.isFetching;
  return { ...query, current };
}
