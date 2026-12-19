// SPDX-License-Identifier: GPL-3.0-or-later
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";

import { commands, type PresetView, type StepView } from "../../bindings";
import { BackendError } from "../browse/useItems";

const KEY = ["rename-presets"];

/** Rename presets (K-6.4): the built-in ones and the user's, kept in `config/rename-presets.json`
 * by the backend. A preset is only a name and its steps. */
export function usePresets() {
  const client = useQueryClient();
  const list = useQuery({
    queryKey: KEY,
    queryFn: async (): Promise<PresetView[]> => {
      const result = await commands.renamePresetsList();
      if (result.status === "error") throw new BackendError(result.error.code);
      return result.data;
    },
  });
  const save = useMutation({
    mutationFn: async ({ name, steps }: { name: string; steps: StepView[] }) => {
      const result = await commands.renamePresetsSave(name, steps);
      if (result.status === "error") throw new BackendError(result.error.code);
      return result.data;
    },
    onSuccess: () => client.invalidateQueries({ queryKey: KEY }),
  });
  const remove = useMutation({
    mutationFn: async (id: string) => {
      const result = await commands.renamePresetsDelete(id);
      if (result.status === "error") throw new BackendError(result.error.code);
    },
    onSuccess: () => client.invalidateQueries({ queryKey: KEY }),
  });
  return { presets: list.data ?? [], save, remove };
}
