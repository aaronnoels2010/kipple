// SPDX-License-Identifier: GPL-3.0-or-later
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { fireEvent, render, screen } from "@testing-library/react";
import { afterEach, expect, it } from "vitest";

import { I18nProvider } from "../../i18n/I18nProvider";
import { BrowseProvider } from "./BrowseProvider";
import { SidebarLocations } from "./SidebarLocations";

afterEach(clearMocks);

it("adds any folder from the sidebar, also as the first one, and says why it can't", async () => {
  const locations: unknown[] = [];
  let refuse = true;
  mockIPC(
    (cmd) => {
      if (cmd === "get_locale") return "en-US";
      if (cmd === "locations_list") return [...locations];
      if (cmd !== "locations_add_via_dialog") return null;
      if (refuse) throw { code: "location_protected", params: {} };
      const added = { id: 4, kind: "custom", path: "/Users/zoe/Projects", enabled: true, online: true, in_sync_root: false, can_trash: true };
      locations.push(added);
      return added;
    },
    { shouldMockEvents: true },
  );
  render(
    <I18nProvider>
      <QueryClientProvider client={new QueryClient()}>
        <BrowseProvider>
          <SidebarLocations onBrowse={() => {}} />
        </BrowseProvider>
      </QueryClientProvider>
    </I18nProvider>,
  );
  const add = await screen.findByRole("button", { name: "Add folder…" });
  fireEvent.click(add);
  expect(await screen.findByRole("alert")).toHaveTextContent("That's a system or protected folder");
  refuse = false;
  fireEvent.click(add);
  expect(await screen.findByRole("button", { name: /Projects$/ })).toBeInTheDocument();
  expect(screen.queryByRole("alert")).toBeNull();
});
