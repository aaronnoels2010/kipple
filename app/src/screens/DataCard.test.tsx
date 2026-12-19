// SPDX-License-Identifier: GPL-3.0-or-later
import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";

import { I18nProvider } from "../i18n/I18nProvider";
import { DataCard } from "./DataCard";

afterEach(() => clearMocks());

function setup() {
  const calls: { cmd: string; args: unknown }[] = [];
  mockIPC((cmd, args) => {
    calls.push({ cmd, args });
    if (cmd === "get_locale") return "en";
    return null;
  });
  render(
    <I18nProvider>
      <DataCard />
    </I18nProvider>,
  );
  return calls;
}

describe("Remove all Kipple data", () => {
  it("needs the typed word, and sends only the confirmation token", async () => {
    const calls = setup();
    fireEvent.click(screen.getByRole("button", { name: /Remove all Kipple data/ }));
    const confirm = screen.getByRole("button", { name: "Remove all data" });
    expect(confirm).toBeDisabled();
    fireEvent.change(screen.getByRole("textbox"), { target: { value: "REMOVE" } });
    expect(confirm).toBeEnabled();
    fireEvent.click(confirm);
    await waitFor(() => expect(calls.some((c) => c.cmd === "data_remove_all")).toBe(true));
    expect(calls.find((c) => c.cmd === "data_remove_all")?.args).toEqual({ confirmation: "remove-all-kipple-data" });
  });

  it("does nothing when the dialog is cancelled", async () => {
    const calls = setup();
    fireEvent.click(screen.getByRole("button", { name: /Remove all Kipple data/ }));
    fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
    expect(calls.some((c) => c.cmd === "data_remove_all")).toBe(false);
  });
});

describe("Diagnostics", () => {
  it("leaves paths out unless the user opts in", async () => {
    const calls = setup();
    fireEvent.click(screen.getByRole("button", { name: "Export diagnostics…" }));
    await waitFor(() => expect(calls.some((c) => c.cmd === "diagnostics_export")).toBe(true));
    expect(calls.find((c) => c.cmd === "diagnostics_export")?.args).toEqual({ includePaths: false });
    fireEvent.click(screen.getByRole("switch", { name: "Include file paths" }));
    fireEvent.click(screen.getByRole("button", { name: "Export diagnostics…" }));
    await waitFor(() => expect(calls.filter((c) => c.cmd === "diagnostics_export")).toHaveLength(2));
    expect(calls.filter((c) => c.cmd === "diagnostics_export")[1]?.args).toEqual({ includePaths: true });
  });
});
