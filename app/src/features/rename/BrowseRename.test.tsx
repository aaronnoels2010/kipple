// SPDX-License-Identifier: GPL-3.0-or-later
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

import type { ItemView } from "../../bindings";
import { I18nProvider } from "../../i18n/I18nProvider";
import { BrowseProvider } from "../browse/BrowseProvider";
import { BrowseScreen } from "../browse/BrowseScreen";

const item = (id: number, name: string): ItemView => ({
  id,
  location_id: 1,
  path: `/d/${name}`,
  name,
  kind: "file",
  size: 1,
  created: null,
  modified: 0,
  last_used: null,
  category: "documents",
  is_hidden: false,
  is_placeholder: false,
  is_screenshot: false,
  offline: false,
});

function renderBrowse(onRename = vi.fn()) {
  mockIPC(
    (cmd) => {
      if (cmd === "get_locale") return "en-US";
      if (cmd === "preview_open" || cmd === "items_get") throw { code: "preview_unsupported", params: {} };
      if (cmd === "locations_list") return [{ id: 1, kind: "downloads", path: "/d", enabled: true, online: true, in_sync_root: false, can_trash: true }];
      if (cmd === "scan_status") return [];
      if (cmd === "items_query") return { items: [item(1, "a.txt"), item(2, "b.txt")], next: null };
      if (cmd === "rename_preview") return { rows: [], step_errors: [], apply_count: 0, skip_count: 0 };
      return null;
    },
    { shouldMockEvents: true },
  );
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  render(
    <I18nProvider>
      <QueryClientProvider client={client}>
        <BrowseProvider>
          <BrowseScreen onRename={onRename} />
        </BrowseProvider>
      </QueryClientProvider>
    </I18nProvider>,
  );
  return onRename;
}

describe("Browse → Rename", () => {
  afterEach(() => clearMocks());

  it("sends the listed Items to the Rename screen", async () => {
    const onRename = renderBrowse();
    fireEvent.click(await screen.findByRole("button", { name: "Rename the 2 listed files…" }));
    expect(onRename).toHaveBeenCalledWith([1, 2]);
  });

  it("F2 renames the selected Item in place, keeping its extension", async () => {
    renderBrowse();
    const list = await screen.findByRole("listbox", { name: "Files" });
    fireEvent.click(await screen.findByText("a.txt"));
    fireEvent.keyDown(list, { key: "F2" });
    const input = await screen.findByRole("textbox", { name: "New name" });
    expect(input).toHaveValue("a");
    expect(screen.getByText(".txt")).toBeInTheDocument();
    fireEvent.keyDown(input, { key: "Escape" });
    expect(screen.queryByRole("textbox", { name: "New name" })).toBeNull();
  });

  it("gives the focus back to where F2 was pressed when the bar closes", async () => {
    renderBrowse();
    const list = await screen.findByRole("listbox", { name: "Files" });
    fireEvent.click(await screen.findByText("a.txt"));
    list.focus();
    fireEvent.keyDown(list, { key: "F2" });
    const input = await screen.findByRole("textbox", { name: "New name" });
    await waitFor(() => expect(input).toHaveFocus());
    fireEvent.keyDown(input, { key: "Escape" });
    expect(list).toHaveFocus();
  });

  it("leaves F2 to a field that has the focus", async () => {
    renderBrowse();
    fireEvent.click(await screen.findByText("a.txt"));
    const select = screen.getAllByRole("combobox")[0]!;
    fireEvent.keyDown(select, { key: "F2" });
    expect(screen.queryByRole("textbox", { name: "New name" })).toBeNull();
  });
});
