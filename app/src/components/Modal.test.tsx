// SPDX-License-Identifier: GPL-3.0-or-later
import * as Dialog from "@radix-ui/react-dialog";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { useState } from "react";
import { describe, expect, it } from "vitest";

import { Modal } from "./Modal";

/** A list that opens a dialog from a key (no Dialog.Trigger), like Browse's Delete. */
function Harness({ removeOpener = false }: { removeOpener?: boolean }) {
  const [open, setOpen] = useState(false);
  return (
    <main>
      <h1 tabIndex={-1}>Browse</h1>
      {!(removeOpener && open) && (
        <div role="listbox" aria-label="Files" tabIndex={0} onKeyDown={(e) => e.key === "Delete" && setOpen(true)} />
      )}
      <Modal open={open} onOpenChange={setOpen} width={400} aria-describedby={undefined}>
        <Dialog.Title>Move to Trash?</Dialog.Title>
        <Dialog.Close autoFocus>Cancel</Dialog.Close>
        <button type="button">Move</button>
      </Modal>
    </main>
  );
}

describe("Modal", () => {
  it("gives focus back to what opened it, though that wasn't a Dialog.Trigger", async () => {
    render(<Harness />);
    const list = screen.getByRole("listbox", { name: "Files" });
    list.focus();
    fireEvent.keyDown(list, { key: "Delete" });
    const dialog = await screen.findByRole("dialog", { name: "Move to Trash?" });
    await waitFor(() => expect(screen.getByRole("button", { name: "Cancel" })).toHaveFocus());
    fireEvent.keyDown(dialog, { key: "Escape" });
    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
    expect(list).toHaveFocus();
  });

  it("loops Option+Tab inside the dialog as Radix loops Tab (WebKit's Tab for every control)", async () => {
    render(<Harness />);
    const list = screen.getByRole("listbox", { name: "Files" });
    list.focus();
    fireEvent.keyDown(list, { key: "Delete" });
    const cancel = await screen.findByRole("button", { name: "Cancel" });
    await waitFor(() => expect(cancel).toHaveFocus());
    const move = screen.getByRole("button", { name: "Move" });
    fireEvent.keyDown(cancel, { key: "Tab", altKey: true });
    expect(move).toHaveFocus();
    fireEvent.keyDown(move, { key: "Tab", altKey: true });
    expect(cancel).toHaveFocus();
    fireEvent.keyDown(cancel, { key: "Tab", altKey: true, shiftKey: true });
    expect(move).toHaveFocus();
  });

  it("falls back to the screen's title when the opener is gone", async () => {
    render(<Harness removeOpener />);
    const list = screen.getByRole("listbox", { name: "Files" });
    list.focus();
    fireEvent.keyDown(list, { key: "Delete" });
    fireEvent.click(await screen.findByRole("button", { name: "Cancel" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
    expect(screen.getByRole("heading", { name: "Browse" })).toHaveFocus();
  });
});
